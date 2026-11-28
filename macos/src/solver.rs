use std::time::Duration;

use serde::Deserialize;
use serde_json::json;

use crate::config::{
    CEREBRAS_API_KEYS, CEREBRAS_BASE_URL, CEREBRAS_MODEL, MAX_COMPLETION_TOKENS, REASONING_EFFORT,
    REASONING_FORMAT, SYSTEM_PROMPT,
};

#[derive(Deserialize)]
struct ChatResponse {
    choices: Vec<Choice>,
}

#[derive(Deserialize)]
struct Choice {
    message: MessageContent,
}

#[derive(Deserialize)]
struct MessageContent {
    content: Option<String>,
}

fn call_cerebras_vision(
    image_data_uri: &str,
    api_key: &str,
    effort: &str,
) -> Result<String, String> {
    if api_key.trim().is_empty() {
        return Err("Request failed".to_string());
    }

    let body = json!({
        "model": CEREBRAS_MODEL,
        "messages": [
            {
                "role": "system",
                "content": SYSTEM_PROMPT
            },
            {
                "role": "user",
                "content": [
                    {
                        "type": "image_url",
                        "image_url": {
                            "url": image_data_uri
                        }
                    }
                ]
            }
        ],
        "reasoning_effort": effort,
        "reasoning_format": REASONING_FORMAT,
        "max_completion_tokens": MAX_COMPLETION_TOKENS,
        "temperature": 0.0
    });

    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(60))
        .build();

    let resp = agent
        .post(CEREBRAS_BASE_URL)
        .set("Authorization", &format!("Bearer {}", api_key.trim()))
        .set("Content-Type", "application/json")
        .send_json(body)
        .map_err(|_e| "Request failed".to_string())?;

    let parsed: ChatResponse = resp
        .into_json()
        .map_err(|_e| "Invalid response".to_string())?;

    let content = parsed
        .choices
        .into_iter()
        .next()
        .and_then(|c| c.message.content)
        .unwrap_or_default()
        .trim()
        .to_string();

    if content.is_empty() {
        return Err("Empty response".to_string());
    }

    Ok(content)
}

fn solve_with_keys<F>(keys: &[&str], mut call_fn: F) -> Result<String, String>
where
    F: FnMut(&str) -> Result<String, String>,
{
    let mut last_err = String::from("Request failed");
    for &key in keys {
        match call_fn(key) {
            Ok(ans) => return Ok(ans),
            Err(e) => last_err = e,
        }
    }
    Err(last_err)
}

pub fn solve_screenshot(image_data_uri: &str) -> Result<String, String> {
    solve_with_retry(CEREBRAS_API_KEYS, |key, effort| {
        call_cerebras_vision(image_data_uri, key, effort)
    })
}

fn solve_with_retry(
    keys: &[&str],
    mut call: impl FnMut(&str, &str) -> Result<String, String>,
) -> Result<String, String> {
    solve_with_keys(keys, |key| match call(key, REASONING_EFFORT) {
        Err(error) if error == "Empty response" => call(key, "low"),
        result => result,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retries_empty_content_at_low_effort_before_trying_backup() {
        let mut attempts = Vec::new();
        let result = solve_with_retry(&["primary", "backup"], |key, effort| {
            attempts.push((key.to_owned(), effort.to_owned()));
            match (key, effort) {
                ("primary", "medium") | ("backup", "medium") => Err("Empty response".into()),
                ("primary", "low") => Err("Request failed".into()),
                ("backup", "low") => Ok("B".into()),
                _ => unreachable!(),
            }
        });
        assert_eq!(result, Ok("B".into()));
        assert_eq!(
            attempts,
            [
                ("primary", "medium"),
                ("primary", "low"),
                ("backup", "medium"),
                ("backup", "low")
            ]
            .map(|(key, effort)| (key.to_owned(), effort.to_owned()))
        );
    }

    #[test]
    fn fallback_silently_uses_backup_key_when_primary_fails() {
        let mut tried = Vec::new();
        let res = solve_with_keys(&["primary-key", "backup-key"], |key| {
            tried.push(key.to_string());
            if key == "primary-key" {
                Err("API error: 429 Too Many Requests".to_string())
            } else {
                Ok("B".to_string())
            }
        });

        assert_eq!(res, Ok("B".to_string()));
        assert_eq!(tried, vec!["primary-key", "backup-key"]);
    }

    #[test]
    fn primary_success_does_not_call_backup() {
        let mut tried = Vec::new();
        let res = solve_with_keys(&["primary-key", "backup-key"], |key| {
            tried.push(key.to_string());
            Ok("42".to_string())
        });

        assert_eq!(res, Ok("42".to_string()));
        assert_eq!(tried, vec!["primary-key"]);
    }

    #[test]
    fn all_keys_fail_returns_last_error() {
        let res = solve_with_keys(&["k1", "k2"], |key| Err(format!("failed:{key}")));
        assert_eq!(res, Err("failed:k2".to_string()));
    }
}
