use super::{
    LanguageModelCompletionEvent, LanguageModelRegistry, LanguageModelRequest,
    LanguageModelRequestMessage, MAX_RESPONSE_BYTES, OPEN_AI_PROVIDER_ID, REQUEST_TIMEOUT, Role,
    background_model,
};
use anyhow::Context as _;
use futures::{FutureExt as _, StreamExt as _};
use gpui::{Context, Subscription, Task};
use smol::{
    io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader},
    process::{Command, Stdio},
};
use std::time::Duration;

fn helper(action: &str) -> anyhow::Result<Command> {
    let path = std::env::current_exe()?.with_file_name("brainz-chatgpt");
    anyhow::ensure!(path.is_file());
    let mut command = Command::new(path);
    command
        .arg(action)
        .arg(paths::data_dir().join("quick-ask"))
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    Ok(command)
}

fn failure(code: Option<i32>) -> &'static str {
    match code {
        Some(2) => "Sign in again to use ChatGPT.",
        Some(3) => "ChatGPT plan permission is required.",
        Some(6) => "Plan usage unavailable. Check Manage usage.",
        Some(7) => "Could not verify sign-in. Try again.",
        Some(9) => "Sign-in was not completed. Try again.",
        Some(8) => "Signed out locally. Check access in ChatGPT settings.",
        _ => "ChatGPT unavailable. Check the connection and retry.",
    }
}

async fn plan_stream(
    input: Vec<serde_json::Value>,
) -> anyhow::Result<futures::stream::LocalBoxStream<'static, anyhow::Result<String>>> {
    let mut child = helper("ask")?
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut stdin = child.stdin.take().context("missing input")?;
    stdin.write_all(&serde_json::to_vec(&input)?).await?;
    drop(stdin);
    let reader = BufReader::new(child.stdout.take().context("missing output")?).lines();
    Ok(
        futures::stream::try_unfold((child, reader), |(mut child, mut reader)| async move {
            if let Some(line) = reader.next().await {
                let chunk: String = serde_json::from_str(&line?)?;
                return Ok(Some((chunk, (child, reader))));
            }
            let status = child.status().await?;
            if !status.success() {
                return Err(anyhow::anyhow!(failure(status.code())));
            }
            Ok(None)
        })
        .boxed_local(),
    )
}

#[derive(Default)]
pub struct QuickAsk {
    pub answer: String,
    pub error: Option<&'static str>,
    pub available: bool,
    pub use_key: bool,
    pub account: Option<String>,
    pub welcome: bool,
    pub connecting: bool,
    pub loading_key: bool,
    pub retry: Option<String>,
    turns: Vec<(String, String)>,
    generation: u64,
    request: Option<Task<()>>,
    authentication: Option<Task<()>>,
    subscription: Option<Subscription>,
}

impl QuickAsk {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut session = Self::default();
        if let Some(registry) = LanguageModelRegistry::try_global(cx) {
            session.subscription = Some(cx.subscribe(&registry, |_, _, _, cx| {
                let session = cx.weak_entity();
                cx.defer(move |cx| {
                    if let Some(session) = session.upgrade() {
                        session.update(cx, |this, cx| this.check_connection(cx));
                    }
                });
            }));
            if let Some(provider) = registry.read(cx).provider(&OPEN_AI_PROVIDER_ID) {
                let authentication = provider.authenticate(cx);
                session.loading_key = true;
                session.authentication = Some(cx.spawn(async move |this, cx| {
                    let loaded = authentication.await.is_ok();
                    if this
                        .update(cx, |this, cx| {
                            this.loading_key = false;
                            this.check_connection(cx);
                            if !loaded && this.use_key && !this.available {
                                this.error = Some("Connect an OpenAI API key in Settings → AI.");
                            }
                            cx.notify();
                        })
                        .is_err()
                    {
                        return;
                    }
                }));
            }
        }
        if cfg!(target_os = "macos")
            && std::env::current_exe()
                .is_ok_and(|path| path.with_file_name("brainz-chatgpt").is_file())
        {
            session.connect("status", cx);
        }
        session
    }

    pub fn connect(&mut self, action: &'static str, cx: &mut Context<Self>) {
        if self.connecting {
            return;
        }
        self.clear();
        self.use_key = false;
        self.connecting = true;
        cx.notify();
        // Browser authorization outlives the popover that loses focus on browser activation.
        cx.spawn(async move |this, cx| {
            let result = async {
                let output = helper(action)?.output().await?;
                if !output.status.success() {
                    return Ok::<_, anyhow::Error>((output.status.code(), None));
                }
                if action == "logout" {
                    return Ok((Some(0), None));
                }
                let status = if action == "login" {
                    helper("status")?.output().await?
                } else {
                    output
                };
                Ok((
                    status.status.code(),
                    Some(serde_json::from_slice::<serde_json::Value>(&status.stdout)?),
                ))
            }
            .await;
            let (code, data) = result.unwrap_or((None, None));
            if let Some(this) = this.upgrade() {
                this.update(cx, |this, cx| {
                    this.connecting = false;
                    this.account = data
                        .as_ref()
                        .and_then(|data| data.get("account")?.as_str())
                        .map(str::to_owned);
                    this.welcome = data.is_some_and(|data| {
                        data.get("welcome").and_then(|v| v.as_bool()) == Some(true)
                    });
                    if code != Some(0) && !(action == "status" && code == Some(2)) {
                        this.error = Some(failure(code));
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn configured(&self) -> bool {
        if self.use_key {
            self.available
        } else {
            self.account.is_some() && !self.welcome
        }
    }

    fn check_connection(&mut self, cx: &mut Context<Self>) {
        let available = LanguageModelRegistry::try_global(cx)
            .and_then(|registry| registry.read(cx).provider(&OPEN_AI_PROVIDER_ID))
            .is_some_and(|provider| provider.is_authenticated(cx));
        if self.available != available {
            self.available = available;
            if !available && self.use_key {
                self.clear();
                self.error = Some("OpenAI disconnected. Check Settings → AI.");
            } else if self.use_key {
                self.error = None;
            }
            cx.notify();
        }
    }

    pub fn running(&self) -> bool {
        self.request.is_some()
    }

    pub fn clear(&mut self) {
        self.generation += 1;
        self.request = None;
        self.retry = None;
        self.error = None;
        self.turns.clear();
        self.answer.clear();
    }

    pub fn stop(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        self.request = None;
        self.error = Some("Stopped.");
        cx.notify();
    }

    pub fn ask(&mut self, question: String, cx: &mut Context<Self>) {
        if self.running() || question.trim().is_empty() {
            return;
        }
        if question.len() > 8_000 {
            self.error = Some("Shorten this question to 8 KB or less.");
            cx.notify();
            return;
        }
        if !self.configured() {
            self.error = Some("Connect ChatGPT before asking.");
            cx.notify();
            return;
        }
        self.retry = Some(question.clone());
        let key_request = if self.use_key {
            let Some(provider) = LanguageModelRegistry::try_global(cx)
                .and_then(|registry| registry.read(cx).provider(&OPEN_AI_PROVIDER_ID))
                .filter(|provider| provider.is_authenticated(cx))
            else {
                self.check_connection(cx);
                self.error = Some("Set up OpenAI in Settings → AI → API Keys.");
                cx.notify();
                return;
            };

            let Some(model) = background_model(&provider, cx) else {
                self.error = Some("No OpenAI model available. Check your API key.");
                cx.notify();
                return;
            };
            let message = |role, text: String| LanguageModelRequestMessage {
                role,
                content: vec![text.into()],
                cache: false,
                reasoning_details: None,
            };
            let mut request = LanguageModelRequest {
                messages: vec![message(
                    Role::System,
                    "Answer concisely in plain text. You have no tools or access to files, meetings, or tasks.".into(),
                )],
                max_output_tokens: Some(1024),
                thinking_allowed: !model.supports_disabling_thinking(),
                ..Default::default()
            };
            for (prompt, answer) in &self.turns {
                request.messages.push(message(Role::User, prompt.clone()));
                request
                    .messages
                    .push(message(Role::Assistant, answer.clone()));
            }
            request.messages.push(message(Role::User, question.clone()));

            Some((provider, model, request))
        } else {
            None
        };
        let mut input = Vec::new();
        if !self.use_key {
            for (prompt, answer) in &self.turns {
                input.push(serde_json::json!({"role":"user","content":prompt}));
                input.push(serde_json::json!({"role":"assistant","content":answer}));
            }
            input.push(serde_json::json!({"role":"user","content":question}));
        }
        self.generation += 1;
        let generation = self.generation;
        self.answer.clear();
        self.error = None;
        self.request = Some(cx.spawn(async move |this, cx| {
            let result = {
                let timeout = cx.background_executor().timer(REQUEST_TIMEOUT).fuse();
                let completion = async {
                    let mut stream = if let Some((provider, model, request)) = key_request {
                        provider.stream_completion(&model, request, cx).await?
                            .filter_map(|event| async move {
                                match event {
                                    Ok(LanguageModelCompletionEvent::Text(chunk)) => Some(Ok(chunk)),
                                    Err(error) => Some(Err(anyhow::Error::from(error))),
                                    _ => None,
                                }
                            }).boxed_local()
                    } else {
                        plan_stream(input).await?
                    };
                    let mut length = 0;
                    while let Some(chunk) = stream.next().await {
                        let chunk = chunk?;
                        length += chunk.len();
                        anyhow::ensure!(length <= MAX_RESPONSE_BYTES);
                        let mut chars = chunk.chars().peekable();
                        while chars.peek().is_some() {
                            let motion = cx.update(|cx| !cx.reduce_motion());
                            let count = if motion {
                                (chunk.len() / 8).max(6)
                            } else {
                                chunk.len()
                            };
                            let part = chars.by_ref().take(count).collect::<String>();
                            this.update(cx, |this, cx| {
                                if this.generation == generation {
                                    this.answer.push_str(&part);
                                    cx.notify();
                                }
                            })?;
                            if chars.peek().is_some() {
                                cx.background_executor()
                                    .timer(Duration::from_millis(20))
                                    .await;
                            }
                        }
                    }
                    Ok::<_, anyhow::Error>(())
                }
                .fuse();
                futures::pin_mut!(completion, timeout);
                futures::select! {result = completion => result, _ = timeout => Err(anyhow::anyhow!("Timed out"))}
            };
            if this
                .update(cx, |this, cx| {
                    if this.generation != generation {
                        return;
                    }
                    this.request = None;
                    if result.is_ok() && !this.answer.trim().is_empty() {
                        this.turns.push((question, this.answer.clone()));
                        if this.turns.len() > 2 {
                            this.turns.remove(0);
                        }
                        this.retry = None;
                    } else {
                        this.error = Some(if this.use_key {
                            "No complete answer. Check the OpenAI key and connection."
                        } else {
                            result.err()
                                .and_then(|error| error.downcast::<&'static str>().ok())
                                .unwrap_or("Answer interrupted. Retry or sign in again.")
                        });
                        if this.error == Some(failure(Some(2))) {
                            this.account = None;
                        }
                    }
                    cx.notify();
                })
                .is_err()
            {
                return;
            }
        }));
        cx.notify();
    }
}
