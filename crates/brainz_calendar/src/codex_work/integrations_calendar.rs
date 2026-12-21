// Calendar changes use the existing per-call review and native installation grant.
use super::*;

fn candidate(event: &Value) -> Option<Value> {
    if event["organizer"]["self"] != true
        || event["status"] != "confirmed"
        || event["locked"] == true
        || !event["recurrence"].is_null()
        || event["eventType"]
            .as_str()
            .is_some_and(|kind| kind != "default")
    {
        return None;
    }
    Some(json!({
        "id": segment(plain(event,"id").ok()?).ok()?,
        "title": plain(event,"summary").ok()?,
        "original_start": time(&event["start"],"dateTime").ok()?,
        "original_end": time(&event["end"],"dateTime").ok()?,
        "version": plain(event,"updated").ok()?,
    }))
}

fn changes(event: &Value, args: &Value, now: DateTime<Utc>) -> Result<Value> {
    let current = candidate(event).context("Choose a timed event you organize")?;
    for field in ["id", "title", "version", "original_start", "original_end"] {
        ensure!(
            current[field] == args[field],
            "Invite changed. Look it up again before moving it."
        );
    }
    let start = time(args, "start")?;
    let end = time(args, "end")?;
    ensure!(
        start > now
            && start != time(args, "original_start")?
            && end > start
            && end - start <= Duration::days(1),
        "Choose a new future meeting time"
    );
    Ok(json!({"start":{"dateTime":args["start"]},"end":{"dateTime":args["end"]}}))
}

fn destination_busy(response: &Value, id: &str) -> Result<bool> {
    let items = response["items"]
        .as_array()
        .context("Could not check destination")?;
    Ok(!response["nextPageToken"].is_null()
        || items.iter().any(|other| {
            other["id"] != id
                && other["status"] != "cancelled"
                && other["transparency"] != "transparent"
        }))
}

#[test]
fn overlapping_occurrences_do_not_get_merged_or_silently_replaced() -> Result<()> {
    let mut response = json!({"items":[{"id":"series_1"}, {"id":"series_2"}]});
    assert!(destination_busy(&response, "series_1")?);
    response["items"][1]["status"] = json!("cancelled");
    assert!(!destination_busy(&response, "series_1")?);
    assert!(destination_busy(&json!({}), "series_1").is_err());
    Ok(())
}

impl Invocation<'_> {
    pub(super) async fn find_events(&self, args: &Value) -> Result<Value> {
        let start = time(args, "start")?;
        let end = time(args, "end")?;
        ensure!(
            end > start && end - start <= Duration::days(31),
            "Search at most one month"
        );
        let result = self.google("calendar events list",json!({
            "calendarId":"primary","timeMin":start,"timeMax":end,"q":plain(args,"query")?,
            "singleEvents":true,"orderBy":"startTime","maxResults":20,
            "fields":"nextPageToken,items(id,summary,organizer/self,status,locked,eventType,updated,start,end,recurrence)"
        }),Value::Null).await?;
        let events: Vec<_> = result["items"]
            .as_array()
            .context("Calendar unavailable")?
            .iter()
            .filter_map(candidate)
            .collect();
        Ok(json!({"events":events,"partial":!result["nextPageToken"].is_null()}))
    }

    pub(super) async fn move_event(&self, args: &Value) -> Result<Value> {
        let id = segment(plain(args, "id")?)?;
        let query = json!({"calendarId":"primary","eventId":id});
        let destination = self
            .google(
                "calendar events list",
                json!({
                    "calendarId":"primary", "singleEvents":true, "timeMin":time(args,"start")?,
                    "timeMax":time(args,"end")?, "maxResults":25,
                    "fields":"nextPageToken,items(id,status,transparency)"
                }),
                Value::Null,
            )
            .await?;
        if destination_busy(&destination, id)? {
            return Ok(
                json!({"moved":false,"reason":"An event already occupies this time. Ask which occurrence to keep or choose another time."}),
            );
        }
        let current = self
            .google("calendar events get", query.clone(), Value::Null)
            .await?;
        let patch = changes(&current, args, Utc::now())?;
        let mut params = query.clone();
        params["sendUpdates"] = json!("all");
        let uncertain = "Move unconfirmed. Check Google Calendar before retrying.";
        self.google("calendar events patch", params, patch)
            .await
            .context(uncertain)?;
        let saved = self
            .google("calendar events get", query, Value::Null)
            .await
            .context(uncertain)?;
        ensure!(
            saved["id"] == id
                && saved["status"] == "confirmed"
                && time(&saved["start"], "dateTime").context(uncertain)? == time(args, "start")?
                && time(&saved["end"], "dateTime").context(uncertain)? == time(args, "end")?,
            "{uncertain}"
        );
        Ok(
            json!({"moved":true,"id":id,"start":args["start"],"end":args["end"],"url":saved["htmlLink"]}),
        )
    }
}

#[test]
fn calendar_move_requires_the_exact_organizer_instance_and_only_patches_times() -> Result<()> {
    let mut event = json!({"id":"sync_20270101T110000Z","status":"confirmed","summary":"Sync",
        "updated":"2026-12-01T00:00:00Z","organizer":{"self":true},"start":{"dateTime":"2027-01-01T11:00:00Z"},
        "end":{"dateTime":"2027-01-01T11:30:00Z"},"attendees":[{"email":"private@example.org"}]});
    let mut args = candidate(&event).context("selectable")?;
    assert!(args.get("attendees").is_none());
    args["start"] = json!("2027-01-01T12:00:00+00:00");
    args["end"] = json!("2027-01-01T12:30:00+00:00");
    let now = time(&event, "updated")?;
    let patch = changes(&event, &args, now)?;
    assert_eq!(
        patch,
        json!({"start":{"dateTime":args["start"]},"end":{"dateTime":args["end"]}})
    );
    event["updated"] = json!("2026-12-02T01:00:00Z");
    assert!(changes(&event, &args, now).is_err());
    event["organizer"]["self"] = json!(false);
    assert!(candidate(&event).is_none());
    event["organizer"]["self"] = json!(true);
    event["recurrence"] = json!(["RRULE:FREQ=DAILY"]);
    assert!(candidate(&event).is_none());
    Ok(())
}
