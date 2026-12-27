//! A tiny JSON writer for [`Summary`](crate::Summary): keeps serde out of the binary.

use crate::{FileError, Summary, SyncSummary};
use std::fmt::Write;

fn esc(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

impl Summary {
    /// The full summary as a JSON object.
    pub fn to_json(&self) -> String {
        let mut o = String::with_capacity(1024);
        o.push('{');
        let nums: [(&str, u64); 12] = [
            ("files_total", self.files_total),
            ("retries", self.retries),
            ("files_copied", self.files_copied),
            ("files_failed", self.files_failed),
            ("bytes_copied", self.bytes_copied),
            ("dirs_created", self.dirs_created),
            ("symlinks_created", self.symlinks_created),
            ("hardlinks_created", self.hardlinks_created),
            ("verified_files", self.verified_files),
            ("verify_mismatches", self.verify_mismatches),
            ("threads", self.threads as u64),
            ("errors_total", self.errors_total),
        ];
        for (k, v) in nums {
            let _ = write!(o, "\"{k}\":{v},");
        }
        let _ = write!(o, "\"elapsed_secs\":{},\"throughput_mb_s\":{},", self.elapsed_secs, self.throughput_mb_s);
        for (k, m) in [("src_medium", self.src_medium), ("dst_medium", self.dst_medium)] {
            let _ = write!(o, "\"{k}\":");
            match m {
                Some(m) => esc(&mut o, &format!("{m:?}")),
                None => o.push_str("null"),
            }
            o.push(',');
        }
        for (k, map) in [("strategies", &self.strategies), ("dropped", &self.dropped)] {
            let _ = write!(o, "\"{k}\":{{");
            for (i, (name, n)) in map.iter().enumerate() {
                if i > 0 {
                    o.push(',');
                }
                esc(&mut o, name);
                let _ = write!(o, ":{n}");
            }
            o.push_str("},");
        }
        o.push_str("\"governor\":[");
        for (i, (t, n, r)) in self.governor.iter().enumerate() {
            if i > 0 {
                o.push(',');
            }
            let _ = write!(o, "[{t:.3},{n},{r:.1}]");
        }
        o.push_str("],");
        o.push_str("\"phases\":{");
        for (i, (k, v)) in self.phases.iter().enumerate() {
            if i > 0 {
                o.push(',');
            }
            let _ = write!(o, "\"{k}\":{v:.4}");
        }
        o.push_str("},");
        o.push_str("\"limitations\":[");
        for (i, l) in self.limitations.iter().enumerate() {
            if i > 0 {
                o.push(',');
            }
            esc(&mut o, l);
        }
        o.push_str("],\"errors\":[");
        write_errors(&mut o, &self.errors);
        o.push_str("]}");
        o
    }
}

impl SyncSummary {
    /// The plan and the changes actually applied, as a JSON object.
    pub fn to_json(&self) -> String {
        let mut output = format!(
            "{{\"dry_run\":{},\"plan_complete\":{},\"changes_truncated\":{},",
            self.dry_run, self.plan_complete, self.changes_truncated,
        );
        for (key, value) in [
            ("files_total", self.files_total),
            ("files_unchanged", self.files_unchanged),
            ("files_to_copy", self.files_to_copy),
            ("files_to_update", self.files_to_update),
            ("dirs_to_create", self.dirs_to_create),
            ("files_copied", self.files_copied),
            ("dirs_created", self.dirs_created),
            ("bytes_copied", self.bytes_copied),
            ("verified_files", self.verified_files),
            ("verify_mismatches", self.verify_mismatches),
            ("skipped", self.skipped),
            ("errors_total", self.errors_total),
        ] {
            let _ = write!(output, "\"{key}\":{value},");
        }
        output.push_str("\"changes\":[");
        for (index, change) in self.changes.iter().enumerate() {
            if index > 0 {
                output.push(',');
            }
            output.push_str("{\"action\":");
            esc(&mut output, change.action);
            output.push_str(",\"path\":");
            esc(&mut output, &change.path.to_string_lossy());
            output.push('}');
        }
        output.push_str("],\"dropped\":{");
        for (index, (name, count)) in self.dropped.iter().enumerate() {
            if index > 0 {
                output.push(',');
            }
            esc(&mut output, name);
            let _ = write!(output, ":{count}");
        }
        output.push_str("},\"errors\":[");
        write_errors(&mut output, &self.errors);
        output.push_str("]}");
        output
    }
}

fn write_errors(output: &mut String, errors: &[FileError]) {
    for (index, error) in errors.iter().enumerate() {
        if index > 0 {
            output.push(',');
        }
        output.push_str("{\"path\":");
        esc(output, &error.path);
        output.push_str(",\"op\":");
        esc(output, error.op);
        output.push_str(",\"message\":");
        esc(output, &error.message);
        output.push('}');
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_and_shapes() {
        let mut s = Summary::default();
        s.dropped.insert("a\"b".into(), 2);
        s.errors.push(crate::FileError { path: "C:\\x\ny".into(), op: "copy", message: "bad\t".into() });
        let j = s.to_json();
        assert!(j.starts_with('{') && j.ends_with('}'));
        assert!(j.contains(r#""a\"b":2"#));
        assert!(j.contains(r#""path":"C:\\x\ny""#));
        assert!(j.contains(r#""message":"bad\t""#));
    }
}
