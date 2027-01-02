//! Places that take a clip and give back an address for it.

use crate::tr;
use serde_json::Value;

/// How to give a file to a place on the web. Every one of them wants a form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Uploader {
    pub name: String,
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub fields: Vec<(String, String)>,
    /// What the form calls the file.
    pub file: String,
    /// How to find the address in the answer, as ShareX writes it. Empty when it is the answer.
    pub link: String,
    pub error: String,
}

/// The ones that Kept knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Service {
    Catbox,
    Litterbox,
    EzHost,
    Nest,
}

impl Service {
    pub const ALL: [Self; 4] = [Self::Catbox, Self::Litterbox, Self::EzHost, Self::Nest];

    /// A short name for files.
    pub fn id(self) -> &'static str {
        match self {
            Self::Catbox => "catbox",
            Self::Litterbox => "litterbox",
            Self::EzHost => "e-z.host",
            Self::Nest => "nest",
        }
    }

    pub fn needs_key(self) -> bool {
        matches!(self, Self::EzHost | Self::Nest)
    }

    pub fn uploader(self, key: &str) -> Uploader {
        let (name, url, file, link) = match self {
            Self::Catbox => ("Catbox", "https://catbox.moe/user/api.php", "fileToUpload", ""),
            Self::Litterbox => {
                ("Litterbox", "https://litterbox.catbox.moe/resources/internals/api.php", "fileToUpload", "")
            }
            Self::EzHost => ("e-z.host", "https://api.e-z.host/files", "file", "{json:imageUrl}"),
            Self::Nest => ("nest.rip", "https://nest.rip/api/files/upload", "file", "{json:fileURL}"),
        };
        let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
        Uploader {
            name: name.into(),
            method: "POST".into(),
            url: url.into(),
            headers: match self {
                Self::EzHost => vec![pair("key", key)],
                Self::Nest => vec![pair("Authorization", key)],
                _ => vec![],
            },
            fields: match self {
                Self::Catbox => vec![pair("reqtype", "fileupload")],
                Self::Litterbox => vec![pair("reqtype", "fileupload"), pair("time", "72h")],
                _ => vec![],
            },
            file: file.into(),
            link: link.into(),
            error: if self.needs_key() { "{json:error}".into() } else { String::new() },
        }
    }
}

/// Reads the file that such a place gives its users for ShareX.
pub fn sharex(text: &str) -> Result<Uploader, String> {
    let v: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|_| tr!("This is not a file for ShareX."))?;
    let read = |key: &str| v[key].as_str().unwrap_or_default().to_string();
    let url = read("RequestURL");
    if url.is_empty() {
        return Err(tr!("This is not a file for ShareX."));
    }
    let server = url.split("://").nth(1).and_then(|r| r.split(['/', '?']).next()).unwrap_or_default();
    // Without a lock anyone on the way could read the key. Only this PC itself is fine.
    if !url.starts_with("https://") && !(url.starts_with("http://127.0.0.1:")) {
        return Err(tr!("Its address is not a safe one (https)."));
    }
    let method = Some(read("RequestMethod")).filter(|m| !m.is_empty()).unwrap_or("POST".into());
    let body = read("Body");
    let form = body.is_empty() || body.eq_ignore_ascii_case("MultipartFormData");
    if !form || !["POST", "PUT", "PATCH"].contains(&method.to_uppercase().as_str()) {
        return Err(tr!("Kept cannot send files the way this one asks for."));
    }
    let pairs = |key: &str| -> Result<Vec<(String, String)>, String> {
        let all = v[key].as_object().into_iter().flatten();
        all.map(|(k, v)| {
            let v = v.as_str().map_or_else(|| v.to_string(), String::from);
            Ok((k.clone(), v))
        })
        .collect()
    };
    let mut all = Uploader {
        name: Some(read("Name")).filter(|n| !n.is_empty()).unwrap_or(server.into()),
        method: method.to_uppercase(),
        url,
        headers: pairs("Headers")?,
        fields: pairs("Arguments")?,
        file: Some(read("FileFormName")).filter(|f| !f.is_empty()).unwrap_or("file".into()),
        link: read("URL"),
        error: read("ErrorMessage"),
    };
    // Kept writes the kind of what it sends by itself.
    all.headers.retain(|(k, _)| !["content-type", "content-length"].contains(&k.to_lowercase().as_str()));
    let parameters = pairs("Parameters")?;
    for (n, (k, v)) in parameters.iter().enumerate() {
        all.url.push(if n == 0 && !all.url.contains('?') { '?' } else { '&' });
        all.url.push_str(&format!("{}={}", escape(k), escape(v)));
    }
    let asks = all.headers.iter().chain(&all.fields).map(|(_, v)| v).chain([&all.url]);
    // Better now than in the middle of sharing.
    if asks.into_iter().any(|t| fill(t, "", None).is_none()) || fill(&all.link, "", Some("{}")).is_none() {
        return Err(tr!("This file uses something of ShareX that Kept does not have."));
    }
    let plain = |t: &str| !t.contains(['\r', '\n']);
    if !all.headers.iter().all(|(k, v)| plain(k) && plain(v)) {
        return Err(tr!("This is not a file for ShareX."));
    }
    Ok(all)
}

fn escape(t: &str) -> String {
    let mut out = String::new();
    for b in t.bytes() {
        // Words in braces are filled in later.
        if b.is_ascii_alphanumeric() || b"-_.~{}:".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Fills in ShareX's words, such as "{filename}" and "{json:data.url}", and the same as older files
/// have them, "$json:url$". None for one that Kept does not know. What the answer lacks is empty.
fn fill(text: &str, file: &str, answer: Option<&str>) -> Option<String> {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find(['{', '$', '\\']) {
        out.push_str(&rest[..at]);
        let (sign, after) = rest[at..].split_at(1);
        if sign == "\\" {
            let c = after.chars().next()?;
            out.push(c);
            rest = &after[c.len_utf8()..];
            continue;
        }
        let end = after.find(if sign == "{" { '}' } else { '$' });
        let Some(end) = end else {
            // A price, or a password with such a sign in it.
            out.push_str(sign);
            rest = after;
            continue;
        };
        let word = &after[..end];
        let (what, more) = word.split_once(':').unwrap_or((word, ""));
        match (what, answer) {
            ("filename", _) => out.push_str(file),
            ("response", Some(a)) => out.push_str(a.trim()),
            ("json", Some(a)) => {
                let v = serde_json::from_str(a).unwrap_or(Value::Null);
                out.push_str(&find(&v, more.rsplit('|').next().unwrap_or(more)));
            }
            _ => return None,
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Some(out)
}

/// What is at a path such as "files[0].url".
fn find(v: &Value, path: &str) -> String {
    let path = path.trim_start_matches("$.").replace('[', ".").replace([']', '\'', '"'], "");
    let mut at = v;
    for step in path.split('.').filter(|s| !s.is_empty()) {
        at = step.parse::<usize>().ok().and_then(|n| at.get(n)).unwrap_or(&at[step]);
    }
    match at {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// Everything that goes before and after the file, and the word between the parts.
pub struct Form {
    pub before: Vec<u8>,
    pub after: Vec<u8>,
    pub kind: String,
}

impl Uploader {
    /// `mark` is a word that the file does not have in it.
    pub fn form(&self, file: &str, mark: &str) -> Form {
        let plain = |t: &str| t.replace('"', "%22").replace(['\r', '\n'], " ");
        let mut text = String::new();
        for (k, v) in &self.fields {
            let v = fill(v, file, None).unwrap_or_default();
            text.push_str(&format!(
                "--{mark}\r\nContent-Disposition: form-data; name=\"{}\"\r\n\r\n{v}\r\n",
                plain(k)
            ));
        }
        text.push_str(&format!(
            "--{mark}\r\nContent-Disposition: form-data; name=\"{}\"; filename=\"{}\"\r\nContent-Type: video/mp4\r\n\r\n",
            plain(&self.file),
            plain(file)
        ));
        Form {
            before: text.into_bytes(),
            after: format!("\r\n--{mark}--\r\n").into_bytes(),
            kind: format!("multipart/form-data; boundary={mark}"),
        }
    }

    /// The address and headers for one file.
    pub fn ask(&self, file: &str) -> (String, Vec<(String, String)>) {
        let fill = |t: &str| fill(t, file, None).unwrap_or_default();
        (fill(&self.url), self.headers.iter().map(|(k, v)| (k.clone(), fill(v))).collect())
    }

    /// The address of the clip, or why there is none.
    pub fn answer(&self, status: u32, answer: &str) -> Result<String, String> {
        let link = if self.link.is_empty() { answer.trim().into() } else { self.read(&self.link, answer) };
        // An address is all that may go to the clipboard and to the browser.
        let good = link.starts_with("https://") || link.starts_with("http://");
        if (200..300).contains(&status) && good && !link.contains(char::is_whitespace) {
            return Ok(link);
        }
        let said = self.read(&self.error, answer);
        let said = if said.trim().is_empty() && !answer.trim_start().starts_with(['<', '{']) {
            answer.trim().into()
        } else {
            said
        };
        let said: String = said.chars().filter(|c| !c.is_control()).take(120).collect();
        Err(match status {
            _ if !said.is_empty() => format!("{}: {said}", self.name),
            401 | 403 => tr!("{} did not accept the key.", self.name),
            413 => tr!("The clip is too big for {}.", self.name),
            _ => tr!("{} answered {}.", self.name, status),
        })
    }

    fn read(&self, text: &str, answer: &str) -> String {
        fill(text, "", Some(answer)).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_file_for_sharex() {
        let u = sharex(
            r#"{"Version":"17.0.0","Name":"Mine","DestinationType":"FileUploader","RequestMethod":"POST",
            "RequestURL":"https://a.com/up","Parameters":{"as":"a b"},"Headers":{"Authorization":"k3y",
            "Content-Type":"x"},"Body":"MultipartFormData","Arguments":{"title":"{filename}","n":5},
            "FileFormName":"f","URL":"https://a.com/{json:files[0].id}","ErrorMessage":"{json:why}"}"#,
        )
        .unwrap();
        assert_eq!(
            (u.name.as_str(), u.url.as_str(), u.file.as_str()),
            ("Mine", "https://a.com/up?as=a%20b", "f")
        );
        assert_eq!(u.ask("c.mp4").1, [("Authorization".into(), "k3y".into())]);
        let f = u.form("c\".mp4", "XX");
        let text = String::from_utf8(f.before).unwrap();
        assert!(text.contains("name=\"title\"\r\n\r\nc\".mp4\r\n"), "{text}");
        assert!(text.contains("name=\"n\"\r\n\r\n5\r\n"), "{text}");
        assert!(text.contains("name=\"f\"; filename=\"c%22.mp4\""), "{text}");
        assert_eq!(f.after, b"\r\n--XX--\r\n");
        assert_eq!(u.answer(200, r#"{"files":[{"id":"z9"}]}"#), Ok("https://a.com/z9".into()));
        assert_eq!(u.answer(400, r#"{"why":"too big"}"#), Err("Mine: too big".into()));
    }

    #[test]
    fn reads_older_files_too() {
        let old = r#"{"RequestURL":"https://b.org/api","FileFormName":"file","URL":"$json:data.url$"}"#;
        let u = sharex(old).unwrap();
        assert_eq!((u.name.as_str(), u.method.as_str()), ("b.org", "POST"));
        assert_eq!(u.answer(200, r#"{"data":{"url":"https://b.org/1"}}"#), Ok("https://b.org/1".into()));
    }

    #[test]
    fn refuses_what_it_cannot_do() {
        for bad in [
            "hello",
            "{}",
            r#"{"RequestURL":"http://a.com/up"}"#,
            r#"{"RequestURL":"http://127.0.0.1.evil.com/up"}"#,
            r#"{"RequestURL":"https://a.com/up","Body":"JSON"}"#,
            r#"{"RequestURL":"https://a.com/up","RequestMethod":"GET"}"#,
            r#"{"RequestURL":"https://a.com/up","URL":"{regex:a}"}"#,
            r#"{"RequestURL":"https://a.com/up","Headers":{"a":"{inputbox}"}}"#,
            r#"{"RequestURL":"https://a.com/up","Headers":{"a":"b\r\nc: d"}}"#,
        ] {
            assert!(sharex(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn only_an_address_is_an_answer() {
        let u = Service::Catbox.uploader("");
        assert_eq!(
            u.answer(200, "https://files.catbox.moe/abc.mp4\n"),
            Ok("https://files.catbox.moe/abc.mp4".into())
        );
        assert_eq!(u.answer(200, "No files given"), Err("Catbox: No files given".into()));
        assert!(u.answer(200, "file:///c:/x.exe").is_err());
        assert!(u.answer(502, "<html>").unwrap_err().contains("502"));
        let e = Service::EzHost.uploader("k");
        assert_eq!(e.ask("a").1, [("key".into(), "k".into())]);
        let yes =
            r#"{"success":true,"imageUrl":"https://i.e-z.host/a.mp4","rawUrl":"https://r2.e-z.host/a"}"#;
        assert_eq!(e.answer(200, yes), Ok("https://i.e-z.host/a.mp4".into()));
        assert!(e.answer(401, "{}").unwrap_err().contains("e-z.host"));
    }
}
