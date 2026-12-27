//! A local stdio program or a remote address. The definition is checked
//! before anything starts, and every refusal names the field.
use super::{launch::Runner, manage::Code};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// A built-in template. It adds required fields and a connection test, nothing else.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Preset {
    Ssh,
    Mysql,
    Mssql,
    Redis,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Refusal {
    /// Not valid JSON. The position is given.
    Json,
    /// The content must be one JSON object.
    Object,
    /// Exactly one of `command` and `url` is needed.
    Kind,
    /// A field that would otherwise be ignored silently.
    Unknown,
    /// Expected a program name or an absolute executable path, not a command line.
    Command,
    Args,
    /// Every value must be a string without line-breaking control characters.
    Text,
    /// The value looks like a password that was hidden before copying.
    Masked,
    /// The template needs this field.
    Required,
    /// A password and a private key cannot be used together.
    Either,
}

#[derive(Debug, PartialEq)]
pub(crate) enum Definition {
    Local {
        runner: Runner,
        args: Vec<String>,
        env: BTreeMap<String, String>,
    },
    Remote {
        url: String,
        headers: BTreeMap<String, String>,
    },
}

#[derive(Debug, PartialEq)]
pub(crate) struct Rejected {
    pub code: Code,
    pub field: Option<String>,
    /// Line and column, starting at 1.
    pub at: Option<(usize, usize)>,
}

fn refuse(code: Refusal, field: &str) -> Rejected {
    Rejected {
        code: Code::Refusal(code),
        field: (!field.is_empty()).then(|| field.chars().take(100).collect()),
        at: None,
    }
}

fn strings(fields: &Map<String, Value>, group: &str) -> Result<BTreeMap<String, String>, Rejected> {
    let Some(value) = fields.get(group) else {
        return Ok(BTreeMap::new());
    };
    let values = value
        .as_object()
        .ok_or_else(|| refuse(Refusal::Text, group))?;
    let mut out = BTreeMap::new();
    for (name, value) in values {
        let bad_name = name.is_empty()
            || name.len() > 128
            || name
                .chars()
                .any(|c| c == '=' || c.is_control() || c.is_whitespace());
        let text = value
            .as_str()
            .filter(|text| !bad_name && !text.contains('\0'))
            .ok_or_else(|| refuse(Refusal::Text, name))?;
        let hidden = text.trim_start_matches("Bearer ");
        if hidden.chars().count() >= 3 && hidden.chars().all(|c| matches!(c, '*' | '•' | '●')) {
            return Err(refuse(Refusal::Masked, name));
        }
        out.insert(name.clone(), text.to_owned());
    }
    Ok(out)
}

impl Preset {
    fn required(self) -> &'static [&'static str] {
        match self {
            Self::Ssh => &["SSH_HOST", "SSH_USERNAME"],
            Self::Mysql => &["MYSQL_HOST", "MYSQL_USER"],
            Self::Mssql => &[
                "MSSQL_SERVER",
                "MSSQL_USER",
                "MSSQL_PASSWORD",
                "MSSQL_DATABASE",
            ],
            Self::Redis => &["HOST"],
        }
    }

    fn check(self, env: &BTreeMap<String, String>) -> Result<(), Rejected> {
        let filled = |name: &str| env.get(name).is_some_and(|v| !v.trim().is_empty());
        if let Some(name) = self.required().iter().find(|name| !filled(name)) {
            return Err(refuse(Refusal::Required, name));
        }
        if self == Self::Ssh {
            match (filled("SSH_PASSWORD"), filled("SSH_PRIVATE_KEY_PATH")) {
                (false, false) => return Err(refuse(Refusal::Required, "SSH_PASSWORD")),
                (true, true) => return Err(refuse(Refusal::Either, "SSH_PRIVATE_KEY_PATH")),
                _ => {}
            }
            let skip = env.get("SSH_SKIP_HOST_VERIFICATION").map(String::as_str);
            if !filled("SSH_HOST_FINGERPRINT") && skip != Some("true") {
                return Err(refuse(Refusal::Required, "SSH_HOST_FINGERPRINT"));
            }
        }
        Ok(())
    }
}

impl Definition {
    pub(crate) fn parse(content: &str, preset: Option<Preset>) -> Result<Self, Rejected> {
        let value: Value = serde_json::from_str(content).map_err(|e| Rejected {
            at: Some((e.line().max(1), e.column().max(1))),
            ..refuse(Refusal::Json, "")
        })?;
        let fields = value
            .as_object()
            .ok_or_else(|| refuse(Refusal::Object, ""))?;
        let local = match (fields.get("command"), fields.get("url")) {
            (Some(_), None) => true,
            (None, Some(_)) => false,
            _ => return Err(refuse(Refusal::Kind, "")),
        };
        let allowed: &[&str] = if local {
            &["type", "command", "args", "env"]
        } else {
            &["type", "url", "headers"]
        };
        if let Some(name) = fields.keys().find(|name| !allowed.contains(&name.as_str())) {
            return Err(refuse(Refusal::Unknown, name));
        }
        // Other clients write a type. It must agree with the rest instead of being ignored.
        if let Some(kind) = fields.get("type") {
            let fits = match kind.as_str() {
                Some("stdio") => local,
                Some("http" | "streamable-http" | "streamableHttp") => !local,
                _ => false,
            };
            if !fits {
                return Err(refuse(Refusal::Kind, "type"));
            }
        }
        if !local {
            let url = fields["url"]
                .as_str()
                .ok_or_else(|| refuse(Refusal::Text, "url"))?;
            if preset.is_some() {
                return Err(refuse(Refusal::Kind, "url"));
            }
            return Ok(Self::Remote {
                url: url.to_owned(),
                headers: strings(fields, "headers")?,
            });
        }
        let runner = fields["command"]
            .as_str()
            .and_then(Runner::parse)
            .ok_or_else(|| refuse(Refusal::Command, "command"))?;
        let args = match fields.get("args") {
            None => Vec::new(),
            Some(value) => value
                .as_array()
                .and_then(|items| {
                    items
                        .iter()
                        .map(|v| v.as_str().filter(|s| !s.contains('\0')).map(str::to_owned))
                        .collect::<Option<Vec<_>>>()
                })
                .ok_or_else(|| refuse(Refusal::Args, "args"))?,
        };
        // Without a package or script, Node waits for a program on standard input.
        if args.len() > 256
            || (!matches!(runner, Runner::External(_))
                && !args.iter().any(|a| !a.is_empty() && !a.starts_with('-')))
        {
            return Err(refuse(Refusal::Args, "args"));
        }
        let env = strings(fields, "env")?;
        if let Some(preset) = preset {
            preset.check(&env)?;
        }
        Ok(Self::Local { runner, args, env })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn code(content: Value, preset: Option<Preset>) -> (Refusal, Option<String>) {
        let rejected = Definition::parse(&content.to_string(), preset).unwrap_err();
        let Code::Refusal(code) = rejected.code else {
            panic!("{rejected:?}")
        };
        (code, rejected.field)
    }

    #[test]
    fn local_and_remote_forms_are_accepted_as_written() {
        let npx = json!({"command":"npx","args":["-y","@x/y@1","--flag"],"env":{"A":"1","B":""}});
        let Definition::Local { runner, args, env } =
            Definition::parse(&npx.to_string(), None).unwrap()
        else {
            panic!()
        };
        assert_eq!(runner, Runner::Npx);
        assert_eq!(args, ["-y", "@x/y@1", "--flag"]);
        assert_eq!(env["B"], "");
        for good in [
            json!({"type":"stdio","command":"node","args":["./server.js"]}),
            json!({"command":"uvx","args":["pkg"]}),
            json!({"command":"docker","args":["run","-i","server"]}),
            json!({"command":"python3.12","args":["-m","server"]}),
            json!({"command":"local-mcp"}),
            json!({"command":"local-mcp","args":["--stdio"]}),
            json!({"command":if cfg!(windows) { r"C:\Program Files\MCP\tool.exe" } else { "/opt/MCP tools/service" }}),
            json!({"url":"https://x.invalid/mcp"}),
            json!({"type":"http","url":"https://x.invalid","headers":{"Authorization":"Bearer t"}}),
        ] {
            assert!(Definition::parse(&good.to_string(), None).is_ok(), "{good}");
        }
    }

    #[test]
    fn everything_else_is_refused_by_name() {
        for (content, refusal, field) in [
            (json!([]), Refusal::Object, None),
            (json!({}), Refusal::Kind, None),
            (json!({"command":"npx","url":"x"}), Refusal::Kind, None),
            (json!({"type":"sse","url":"x"}), Refusal::Kind, Some("type")),
            (json!({"mysql":{"command":"npx"}}), Refusal::Kind, None),
            (
                json!({"command":"npx","args":["a"],"cwd":"/"}),
                Refusal::Unknown,
                Some("cwd"),
            ),
            (json!({"url":"x","env":{}}), Refusal::Unknown, Some("env")),
            (
                json!({"command":"uvx package","args":["a"]}),
                Refusal::Command,
                Some("command"),
            ),
            (
                json!({"command":"./local-service","args":["a"]}),
                Refusal::Command,
                Some("command"),
            ),
            (
                json!({"command":["npx"],"args":["a"]}),
                Refusal::Command,
                Some("command"),
            ),
            (json!({"command":"npx"}), Refusal::Args, Some("args")),
            (
                json!({"command":"npx","args":["-y"]}),
                Refusal::Args,
                Some("args"),
            ),
            (
                json!({"command":"npx","args":["a",1]}),
                Refusal::Args,
                Some("args"),
            ),
            (
                json!({"command":"npx","args":["a"],"env":{"P":1}}),
                Refusal::Text,
                Some("P"),
            ),
            (
                json!({"command":"npx","args":["a"],"env":{"A B":"x"}}),
                Refusal::Text,
                Some("A B"),
            ),
            (
                json!({"command":"npx","args":["a"],"env":{"P":"*******"}}),
                Refusal::Masked,
                Some("P"),
            ),
            (
                json!({"url":"x","headers":{"A":"Bearer ***"}}),
                Refusal::Masked,
                Some("A"),
            ),
        ] {
            let field = field.map(str::to_owned);
            assert_eq!(code(content.clone(), None), (refusal, field), "{content}");
        }
        for name in [
            "",
            " ",
            "-arg",
            ".",
            "..",
            "../svc",
            "a|b",
            "a;b",
            "a\nb",
            "a\0b",
            "sh",
            "cmd.exe",
            "start.CMD",
            "run.bat",
        ] {
            assert_eq!(
                code(json!({"command":name}), None).0,
                Refusal::Command,
                "{name:?}"
            );
        }
        for args in [
            json!("--stdio"),
            json!([1]),
            json!(["a\0b"]),
            json!(vec!["arg"; 257]),
        ] {
            assert_eq!(
                code(json!({"command":"uvx","args":args}), None).0,
                Refusal::Args
            );
        }
        let broken = Definition::parse("{\n  \"command\": npx\n}", None).unwrap_err();
        assert_eq!(broken.code, Code::Refusal(Refusal::Json));
        assert_eq!(broken.at.unwrap().0, 2);
    }

    #[test]
    fn templates_name_the_missing_field() {
        let with = |env: Value| json!({"command":"npx","args":["-y","p"],"env":env});
        for (preset, env, refusal, field) in [
            (
                Preset::Mysql,
                json!({"MYSQL_HOST":"h","MYSQL_USER":" "}),
                Refusal::Required,
                "MYSQL_USER",
            ),
            (Preset::Redis, json!({}), Refusal::Required, "HOST"),
            (
                Preset::Mssql,
                json!({"MSSQL_SERVER":"h","MSSQL_USER":"u"}),
                Refusal::Required,
                "MSSQL_PASSWORD",
            ),
            (
                Preset::Ssh,
                json!({"SSH_HOST":"h","SSH_USERNAME":"u"}),
                Refusal::Required,
                "SSH_PASSWORD",
            ),
            (
                Preset::Ssh,
                json!({"SSH_HOST":"h","SSH_USERNAME":"u","SSH_PASSWORD":"p","SSH_PRIVATE_KEY_PATH":"k"}),
                Refusal::Either,
                "SSH_PRIVATE_KEY_PATH",
            ),
            (
                Preset::Ssh,
                json!({"SSH_HOST":"h","SSH_USERNAME":"u","SSH_PASSWORD":"p"}),
                Refusal::Required,
                "SSH_HOST_FINGERPRINT",
            ),
        ] {
            assert_eq!(code(with(env), Some(preset)), (refusal, Some(field.into())));
        }
        let skip = with(
            json!({"SSH_HOST":"h","SSH_USERNAME":"u","SSH_PASSWORD":"p","SSH_SKIP_HOST_VERIFICATION":"true"}),
        );
        assert!(Definition::parse(&skip.to_string(), Some(Preset::Ssh)).is_ok());
    }
}
