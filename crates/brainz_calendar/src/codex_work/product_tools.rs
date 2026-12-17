use super::{Invocation, SALESFORCE, SHEETS, SLIDES, plain, segment, text};
use anyhow::{Context as _, Result, bail, ensure};
use serde_json::{Value, json};
use uuid::Uuid;

fn sheet_range(args: &Value) -> Result<String> {
    let range = plain(args, "range")?.to_ascii_uppercase();
    let (start, end) = range.split_once(':').context("Use a range like A1:F20")?;
    let position = |cell: &str| -> Result<(u8, u32)> {
        let (column, row) = cell.split_at_checked(1).context("Missing column")?;
        ensure!(
            column.bytes().all(|letter| letter.is_ascii_uppercase())
                && row.bytes().all(|digit| digit.is_ascii_digit()),
            "Use columns A–Z and a row number"
        );
        let row = row.parse::<u32>()?;
        ensure!(row > 0);
        Ok((column.as_bytes()[0], row))
    };
    let (left, first) = position(start)?;
    let (right, last) = position(end)?;
    ensure!(
        right >= left && last >= first && last - first < 100,
        "Read up to 100 rows"
    );
    if args.get("tab").is_some() {
        let tab = plain(args, "tab")?.replace('\'', "''");
        ensure!(tab.len() <= 200);
        Ok(format!("'{tab}'!{range}"))
    } else {
        Ok(range)
    }
}

fn spreadsheet(args: &Value) -> Result<Value> {
    let rows = args["rows"].as_array().context("Supply table rows")?;
    ensure!((1..=100).contains(&rows.len()));
    let mut data = Vec::new();
    for row in rows {
        let cells = row.as_array().context("Expected cells")?;
        ensure!((1..=26).contains(&cells.len()) && cells.iter().all(Value::is_string));
        let values = cells
            .iter()
            .map(|cell| json!({"userEnteredValue":{"stringValue":cell}}))
            .collect::<Vec<_>>();
        data.push(json!({"values":values}));
    }
    Ok(json!({"properties":{"title":plain(args,"title")?},"sheets":[{"data":[{"rowData":data}]}]}))
}

fn slides(args: &Value) -> Result<Value> {
    let pages = args["slides"].as_array().context("Supply slides")?;
    ensure!((1..=10).contains(&pages.len()));
    let mut requests = Vec::new();
    for page in pages {
        let title = plain(page, "title")?;
        let body = text(page, "body")?;
        ensure!(
            title.chars().count() <= 110 && body.chars().count() <= 650,
            "Shorten this slide"
        );
        let id = Uuid::new_v4().simple().to_string();
        let title_id = format!("title_{id}");
        let body_id = format!("body_{id}");
        requests.push(json!({"createSlide":{"objectId":format!("slide_{id}"),"slideLayoutReference":{"predefinedLayout":"TITLE_AND_BODY"},"placeholderIdMappings":[
            {"layoutPlaceholder":{"type":"TITLE","index":0},"objectId":title_id},
            {"layoutPlaceholder":{"type":"BODY","index":0},"objectId":body_id}
        ]}}));
        for (object_id, content) in [(title_id, title), (body_id, body)] {
            requests.push(
                json!({"insertText":{"objectId":object_id,"text":content,"insertionIndex":0}}),
            );
        }
    }
    Ok(json!({"requests":requests}))
}

fn salesforce(tool: &str, args: &Value) -> Result<String> {
    let period = plain(args, "period")?;
    ensure!(
        matches!(
            period,
            "LAST_N_DAYS:30" | "LAST_N_DAYS:90" | "THIS_QUARTER" | "LAST_QUARTER"
        ),
        "Choose a supported period"
    );
    let keyword = plain(args, "keyword")?.trim();
    ensure!(
        (2..=80).contains(&keyword.len())
            && keyword
                .chars()
                .all(|ch| ch.is_alphanumeric() || matches!(ch, ' ' | '-' | '&')),
        "Use a simple product keyword"
    );
    let (object, field, date, groups) = match tool {
        "opportunity_summary" => ("Opportunity", "Name", "CloseDate", "StageName, IsWon"),
        "case_summary" => ("Case", "Subject", "CreatedDate", "Reason, Status"),
        _ => bail!("Unsupported Salesforce operation"),
    };
    Ok(format!(
        "SELECT {groups}, COUNT(Id) recordCount FROM {object} WHERE {field} LIKE '%{keyword}%' AND {date} = {period} GROUP BY {groups} LIMIT 100"
    ))
}

impl Invocation<'_> {
    pub(super) async fn product_tool(&self, tool: &str, args: &Value) -> Result<Value> {
        let id = || segment(plain(args, "id")?);
        match (self.server, tool) {
            (SALESFORCE, _) => {
                let query = salesforce(tool, args)?;
                let result = self
                    .invoke(
                        &[
                            "data".into(),
                            "query".into(),
                            "--target-org".into(),
                            "brainz".into(),
                            "--query".into(),
                            query,
                            "--json".into(),
                        ],
                        None,
                    )
                    .await?;
                let rows = result["result"]["records"]
                    .as_array()
                    .context("Salesforce query failed")?;
                Ok(json!({"groups":rows,"possibly_truncated":rows.len()==100}))
            }
            (SHEETS, "read_sheet") => {
                let result=self.google("sheets spreadsheets values get",json!({"spreadsheetId":id()?,"range":sheet_range(args)?,"valueRenderOption":"FORMATTED_VALUE"}),Value::Null).await?;
                Ok(json!({"range":result["range"],"rows":result["values"]}))
            }
            (SHEETS, "create_spreadsheet") => {
                let result = self
                    .google(
                        "sheets spreadsheets create",
                        json!({"fields":"spreadsheetId,spreadsheetUrl"}),
                        spreadsheet(args)?,
                    )
                    .await?;
                Ok(json!({"id":text(&result,"spreadsheetId")?,"url":result["spreadsheetUrl"]}))
            }
            (SLIDES, "create_presentation") => {
                let result = self
                    .google(
                        "slides presentations create",
                        Value::Null,
                        json!({"title":plain(args,"title")?}),
                    )
                    .await?;
                let id = segment(plain(&result, "presentationId")?)?;
                Ok(
                    json!({"id":id,"url":format!("https://docs.google.com/presentation/d/{id}/edit")}),
                )
            }
            (SLIDES, "append_slides") => {
                let id = id()?;
                let result = self
                    .google(
                        "slides presentations batchUpdate",
                        json!({"presentationId":id}),
                        slides(args)?,
                    )
                    .await?;
                ensure!(
                    result["presentationId"] == id,
                    "Verify the presentation before retrying"
                );
                Ok(
                    json!({"id":id,"url":format!("https://docs.google.com/presentation/d/{id}/edit")}),
                )
            }
            (SLIDES, "read_presentation") => {
                let result=self.google("slides presentations get",json!({"presentationId":id()?,"fields":"title,slides(objectId,pageElements(shape(text(textElements(textRun(content))))))"}),Value::Null).await?;
                let pages = result["slides"].as_array().context("No slides")?;
                let mut output = Vec::new();
                for page in pages.iter().take(30) {
                    let mut content = String::new();
                    for element in page["pageElements"].as_array().into_iter().flatten() {
                        for part in element["shape"]["text"]["textElements"]
                            .as_array()
                            .into_iter()
                            .flatten()
                        {
                            if let Some(run) = part["textRun"]["content"].as_str() {
                                content.push_str(run);
                            }
                        }
                        content.push('\n');
                    }
                    output.push(json!({"id":page["objectId"],"text":content.trim().chars().take(1000).collect::<String>()}));
                }
                Ok(json!({"title":result["title"],"slides":output,"partial":true}))
            }
            _ => bail!("Unknown connector operation"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_sheets_and_literal_cells() -> Result<()> {
        assert_eq!(
            sheet_range(&json!({"range":"A1:B100","tab":"Joe's"}))?,
            "'Joe''s'!A1:B100"
        );
        for range in ["A:A", "B2:A1", "A1:F101", "A0:B9", "A1:Z7!A8"] {
            assert!(sheet_range(&json!({"range":range})).is_err());
        }
        let body = spreadsheet(&json!({"title":"Draft","rows":[["=1+2"]]}))?;
        assert_eq!(
            body["sheets"][0]["data"][0]["rowData"][0]["values"][0]["userEnteredValue"],
            json!({"stringValue":"=1+2"})
        );
        Ok(())
    }
    #[test]
    fn slides_only_append_reviewed_text() -> Result<()> {
        let body = slides(&json!({"slides":[{"title":"A","body":"B"},{"title":"C","body":"D"}]}))?;
        let requests = body["requests"].as_array().context("Missing slides")?;
        assert_eq!(requests.len(), 6);
        assert_eq!(
            requests[0]["createSlide"]["placeholderIdMappings"][0]["objectId"],
            requests[1]["insertText"]["objectId"]
        );
        assert_eq!(requests[5]["insertText"]["text"], "D");
        assert!(slides(&json!({"slides":[{"deleteObject":"x"}]})).is_err());
        Ok(())
    }
    #[test]
    fn salesforce_returns_group_counts_only() -> Result<()> {
        let mut args = json!({"keyword":"Add-on","period":"THIS_QUARTER"});
        assert!(
            salesforce("opportunity_summary", &args)?
                .contains("GROUP BY StageName, IsWon LIMIT 100")
        );
        assert!(salesforce("case_summary", &args)?.contains("FROM Case"));
        assert!(salesforce("query", &args).is_err());
        args["keyword"] = json!("x%' OR Name LIKE '%");
        assert!(salesforce("case_summary", &args).is_err());
        Ok(())
    }
}
