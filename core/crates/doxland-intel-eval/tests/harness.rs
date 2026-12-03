#[cfg(test)]
mod cases {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Output};

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Scratch {
            let dir = std::env::temp_dir()
                .join(format!("doxland-intel-eval-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Scratch(dir)
        }

        fn write(&self, rel: &str, content: &str) {
            let path = self.0.join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, content).unwrap();
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    const NOTE: &str = "the shed key is under the blue pot\nwater the beans on friday\n";
    const CODE: &str = "def area(w, h):\n    return w * h\n\n\nprint(area(3, 4))\n";

    fn sample(file: &str, kind: &str, lang: &str, extra: &str) -> String {
        let code_lang = if kind == "code" { "\"python\"" } else { "null" };
        format!(
            r#"{{"file":"{file}","title":"","kind":"{kind}","lang":"{lang}","dir":"ltr","code_lang":{code_lang},"clear":false,{extra}"source":"agent"}}"#
        )
    }

    fn manifest(split: &str, samples: &[String]) -> String {
        format!(
            r#"{{"split":"{split}","engine":1,"samples":[{}]}}"#,
            samples.join(",")
        )
    }

    fn small_corpus(s: &Scratch, split: &str) -> PathBuf {
        s.write(&format!("corpus/{split}/text/note.txt"), NOTE);
        s.write(&format!("corpus/{split}/code/area.txt"), CODE);
        let samples = [
            sample(
                "text/note.txt",
                "text",
                "en",
                r#""blocks":[["paragraph",1,2]],"#,
            ),
            sample(
                "code/area.txt",
                "code",
                "und",
                r#""blocks":[["code",1,5,"python"]],"#,
            ),
        ];
        s.write(
            &format!("corpus/{split}/manifest.json"),
            &manifest(split, &samples),
        );
        s.0.join("corpus").join(split)
    }

    fn eval(args: &[&str], dir: &Path) -> Output {
        Command::new(env!("CARGO_BIN_EXE_doxland-intel-eval"))
            .arg("--corpus")
            .arg(dir)
            .args(args)
            .env_remove("INTEL_BENCH_FACTOR")
            .output()
            .unwrap()
    }

    fn stdout(o: &Output) -> String {
        String::from_utf8_lossy(&o.stdout).into_owned()
    }

    fn words(stem: &str, n: usize) -> String {
        let mut out = String::new();
        for i in 0..n {
            out.push_str(stem);
            out.push_str(&i.to_string());
            out.push(' ');
        }
        out
    }

    fn refused(name: &str, manifest_text: &str, files: &[(&str, &str)]) {
        let s = Scratch::new(&format!("bad-{name}"));
        s.write("c/a.txt", NOTE);
        for (file, content) in files {
            s.write(&format!("c/{file}"), content);
        }
        s.write("c/manifest.json", manifest_text);
        let o = eval(&[], &s.0.join("c"));
        assert_eq!(
            o.status.code(),
            Some(2),
            "{name}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        assert!(o.stdout.is_empty(), "{name}");
    }

    #[test]
    fn reports_without_gates_and_exits_zero() {
        let s = Scratch::new("plain");
        let dir = small_corpus(&s, "dev");
        let o = eval(&[], &dir);
        assert_eq!(
            o.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&o.stderr)
        );
        let out = stdout(&o);
        assert!(out.contains("split dev"));
        assert!(out.contains("confusion"));
        assert!(out.contains("latency (ms)"));
        assert!(!out.contains("gates"));
    }

    #[test]
    fn gate_failures_exit_one_and_name_the_gate() {
        let s = Scratch::new("gate");
        let dir = small_corpus(&s, "dev");
        let o = eval(&["--gate"], &dir);
        assert_eq!(o.status.code(), Some(1));
        let out = stdout(&o);
        assert!(out.contains("FAIL  corpus samples"));
        assert!(out.contains("gates failed"));
    }

    #[test]
    fn details_list_dev_samples_and_are_refused_for_held_out() {
        let s = Scratch::new("details");
        let dev = small_corpus(&s, "dev");
        assert!(stdout(&eval(&["--details"], &dev)).contains("mismatches ("));
        let held = small_corpus(&s, "held-out");
        let o = eval(&["--details"], &held);
        assert_eq!(o.status.code(), Some(2));
        assert!(o.stdout.is_empty());
        assert!(String::from_utf8_lossy(&o.stderr).contains("refused for the held-out split"));
    }

    #[test]
    fn held_out_reports_never_name_files() {
        let s = Scratch::new("aggregate");
        let held = small_corpus(&s, "held-out");
        fs::create_dir_all(s.0.join("corpus/dev")).unwrap();
        fs::create_dir_all(s.0.join("train")).unwrap();
        let out = stdout(&eval(&["--gate"], &held));
        assert!(out.contains("split held-out"));
        assert!(!out.contains("note.txt") && !out.contains("area.txt"));
    }

    #[test]
    fn json_report_is_written() {
        let s = Scratch::new("json");
        let dir = small_corpus(&s, "dev");
        let path = s.0.join("report.json");
        let o = eval(&["--json", path.to_str().unwrap()], &dir);
        assert_eq!(o.status.code(), Some(0));
        let v: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(v["split"], "dev");
        assert_eq!(v["samples"], 2);
        assert!(v["metrics"]["confusion"].is_array());
    }

    #[test]
    fn malformed_manifests_exit_two() {
        let one = |file: &str, kind: &str, extra: &str| {
            manifest("dev", &[sample(file, kind, "en", extra)])
        };
        refused(
            "unknown-member",
            &one("a.txt", "text", r#""colour":"red","#),
            &[],
        );
        let twice = [
            sample("a.txt", "text", "en", ""),
            sample("a.txt", "text", "en", ""),
        ];
        refused("duplicate", &manifest("dev", &twice), &[]);
        refused("missing", &one("gone.txt", "text", ""), &[]);
        refused("dotdot", &one("../a.txt", "text", ""), &[]);
        refused("kind", &one("a.txt", "person", ""), &[]);
        refused(
            "split",
            &manifest("test", &[sample("a.txt", "text", "en", "")]),
            &[],
        );
        refused(
            "block",
            &one("a.txt", "text", r#""blocks":[["paragraph",1,9]],"#),
            &[],
        );
        refused(
            "clear",
            &one("a.txt", "text", "").replace("\"clear\":false", "\"clear\":true"),
            &[],
        );
        refused("not-json", "{\"split\":\"dev\",", &[]);
    }

    #[test]
    fn oversized_files_exit_two() {
        let big = "x".repeat(262_145);
        refused(
            "oversized",
            &manifest("dev", &[sample("big.txt", "text", "en", "")]),
            &[("big.txt", &big)],
        );
    }

    #[test]
    fn bench_factor_is_validated() {
        let s = Scratch::new("factor");
        let dir = small_corpus(&s, "dev");
        let o = Command::new(env!("CARGO_BIN_EXE_doxland-intel-eval"))
            .args(["--corpus", dir.to_str().unwrap(), "--bench"])
            .env("INTEL_BENCH_FACTOR", "0")
            .output()
            .unwrap();
        assert_eq!(o.status.code(), Some(2));
        let out = stdout(&eval(&["--bench"], &dir));
        assert!(out.contains("bench "));
        assert!(out.contains("100 KiB mean (ms)"));
        assert!(!out.contains("text precision"));
    }

    #[test]
    fn leaks_into_held_out_fail_the_gate() {
        let s = Scratch::new("leak");
        let held = small_corpus(&s, "held-out");
        let long = words("leaked word ", 80);
        s.write("corpus/held-out/text/leak.txt", &format!("{long}\n"));
        let samples = [sample("text/leak.txt", "text", "en", "")];
        s.write(
            "corpus/held-out/manifest.json",
            &manifest("held-out", &samples),
        );
        s.write(
            "train/text/en/copy.txt",
            &format!("prefix\n{}\nsuffix", long.replace(' ', "\n")),
        );
        fs::create_dir_all(s.0.join("corpus/dev")).unwrap();
        let out = stdout(&eval(&["--gate"], &held));
        assert!(
            out.contains("1 held-out samples share a 200-byte window"),
            "{out}"
        );
        assert!(out.contains("FAIL  held-out samples sharing a 200-byte window"));
        fs::remove_file(s.0.join("train/text/en/copy.txt")).unwrap();
        let clean = stdout(&eval(&["--gate"], &held));
        assert!(clean.contains("pass  held-out samples sharing a 200-byte window"));
    }

    #[test]
    fn adversarial_runs_list_details_and_check_leaks_into_every_split() {
        let s = Scratch::new("adversarial");
        let adversarial = small_corpus(&s, "adversarial");
        let details = eval(&["--details"], &adversarial);
        assert_eq!(details.status.code(), Some(0));
        assert!(stdout(&details).contains("split adversarial"));
        fs::create_dir_all(s.0.join("corpus/dev")).unwrap();
        fs::create_dir_all(s.0.join("train")).unwrap();
        assert_eq!(eval(&["--gate"], &adversarial).status.code(), Some(2));
        let long = words("borrowed sentence ", 80);
        s.write("corpus/held-out/text/copy.txt", &format!("{long}\n"));
        s.write("corpus/adversarial/text/note.txt", &format!("{long}\n"));
        let out = stdout(&eval(&["--gate"], &adversarial));
        assert!(
            out.contains("1 adversarial samples share a 200-byte window"),
            "{out}"
        );
        assert!(out.contains(
            "FAIL  adversarial samples sharing a 200-byte window with train/ or dev or held-out"
        ));
        assert!(out.contains("text shown as code (text samples with a code block)"));
    }

    #[test]
    fn leak_check_fails_closed_without_references() {
        let s = Scratch::new("noref");
        let held = small_corpus(&s, "held-out");
        let o = eval(&["--gate"], &held);
        assert_eq!(o.status.code(), Some(2));
    }
}
