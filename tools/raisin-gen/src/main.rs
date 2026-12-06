//! raisin-gen: standalone Raisin `.kdl` -> typed `.manda` UI compiler.
//!
//! ```text
//! raisin-gen --input <file.kdl> --out <out.manda> --module <Name> --package <pkg> [--mode ui|direct|nodes] [--direct]
//! raisin-gen --config raisin.kdl
//! raisin-gen --dir <dir> --out-dir <dir> --package <pkg>
//! flags: --check (fail if stale, write nothing)   --raisin-package <pkg>   --direct   --quiet
//! ```

#[allow(dead_code)]
mod kdl;
mod analyze;
mod components;
mod direct;
mod emit;
mod i18n;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use emit::{Mode, Spec};
use i18n::LocaleJob;

const DEFAULT_RAISIN_PKG: &str = "org.grapesnt.raisin";

const HELP: &str = "raisin-gen - Raisin .kdl -> typed .manda UI compiler (deterministic, zero runtime KDL parsing)

USAGE:
  raisin-gen --input <file.kdl> --out <out.manda> --module <Name> --package <pkg> [--mode ui|direct|nodes] [--direct]
  raisin-gen --config <raisin.kdl>
  raisin-gen --dir <dir> --out-dir <dir> --package <pkg>

OPTIONS:
  --mode ui|direct|nodes   ui: validated UI doc + typed State/Actions; direct: direct RaisinNode lowering (zero RaisinKdl);
                           nodes: raw config (buildNodes). Default: ui for *_ui.kdl, otherwise nodes
  --direct                 opt-in direct RaisinNode lowering for ui mode (lets DCE strip raisin_kdl.manda)
  --base <Name>            override base prefix for generated <Name>State and <Name>Actions
  --raisin-package <pkg>   package exporting Raisin types (default org.grapesnt.raisin)
  --check                  write nothing; exit 1 if any output is missing or stale
  --quiet                  only print errors

raisin.kdl (batch):
  raisin-gen package=\"org.grapesnt.weather\" {
      gen \"manda_src/weather_ui.kdl\" out=\"gen/weather_ui_gen.manda\" mode=\"ui\" module=\"WeatherUiGen\"
      gen \"manda_src/weather_config.kdl\" out=\"gen/weather_config_gen.manda\" mode=\"nodes\" module=\"WeatherConfigGen\"
  }
";

struct Job {
    input: PathBuf,
    out: PathBuf,
    module: String,
    base_name: Option<String>,
    package: String,
    raisin_package: String,
    mode: Mode,
    direct: bool,
}

fn pascal(stem: &str) -> String {
    let mut o = String::new();
    let mut up = true;
    for c in stem.chars() {
        if c.is_ascii_alphanumeric() {
            if up {
                o.push(c.to_ascii_uppercase());
                up = false;
            } else {
                o.push(c);
            }
        } else {
            up = true;
        }
    }
    o
}

fn default_mode(p: &Path) -> Mode {
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    if stem.ends_with("_ui") || stem.ends_with("-ui") {
        Mode::Ui
    } else {
        Mode::Nodes
    }
}

fn default_module(p: &Path) -> String {
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("Doc");
    format!("{}Gen", pascal(stem))
}

fn run_job(job: &Job, check: bool, quiet: bool) -> Result<bool, String> {
    let src = fs::read_to_string(&job.input)
        .map_err(|e| format!("cannot read '{}': {}", job.input.display(), e))?;
    let name = job
        .input
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("input.kdl");
    let out = emit::generate(
        &Spec {
            source_name: name,
            source_text: &src,
            base_dir: job.input.parent(),
            module: &job.module,
            base_name: job.base_name.as_deref(),
            package: &job.package,
            raisin_package: &job.raisin_package,
            mode: job.mode,
            direct: job.direct,
        },
        true,
    )?;
    let existing = fs::read_to_string(&job.out).ok();
    let fresh = existing.as_deref() == Some(out.text.as_str());
    if check {
        if !fresh {
            eprintln!("[raisin-gen] STALE {}", job.out.display());
        }
        return Ok(fresh);
    }
    if fresh {
        if !quiet {
            println!("[raisin-gen] up-to-date {}", job.out.display());
        }
        return Ok(true);
    }
    if let Some(parent) = job.out.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("mkdir '{}': {}", parent.display(), e))?;
        }
    }
    fs::write(&job.out, out.text.as_bytes())
        .map_err(|e| format!("write '{}': {}", job.out.display(), e))?;
    if !quiet {
        println!(
            "[raisin-gen] wrote {} ({} nodes, {} slots, {} events{})",
            job.out.display(),
            out.nodes,
            out.slots,
            out.events,
            if job.direct { ", direct" } else { "" }
        );
    }
    Ok(true)
}

enum Task {
    Ui(Job),
    Locales(LocaleJob),
}

fn jobs_from_config(
    path: &Path,
    raisin_pkg_override: Option<&str>,
    cli_direct: bool,
) -> Result<Vec<Task>, String> {
    let text = fs::read_to_string(path)
        .map_err(|e| format!("cannot read '{}': {}", path.display(), e))?;
    let doc = kdl::KdlDocument::parse(&text).map_err(|e| format!("{}: {}", path.display(), e))?;
    let root = doc
        .first("raisin-gen")
        .ok_or_else(|| format!("{}: missing top-level `raisin-gen` node", path.display()))?;
    let base = path.parent().map(|p| p.to_path_buf()).unwrap_or_default();
    let top_pkg = root.prop_str("package").map(str::to_string);
    let top_direct = cli_direct || root.prop_bool("direct").unwrap_or(false);
    let top_rp = raisin_pkg_override
        .map(str::to_string)
        .or_else(|| root.prop_str("raisin-package").map(str::to_string))
        .unwrap_or_else(|| DEFAULT_RAISIN_PKG.to_string());
    let mut tasks = Vec::new();
    for l in root.children_named("locales") {
        let input = l.arg_str(0).ok_or("`locales` needs an input directory or file path")?;
        let out = l
            .prop_str("out")
            .ok_or_else(|| format!("locales \"{}\": missing out=", input))?;
        let package = l
            .prop_str("package")
            .map(str::to_string)
            .or_else(|| top_pkg.clone())
            .ok_or_else(|| {
                format!(
                    "locales \"{}\": missing package (set on `raisin-gen` or on `locales`)",
                    input
                )
            })?;
        let elyx_out = l
            .prop_str("elyx-out")
            .or_else(|| l.prop_str("elyx_out"))
            .map(|p| base.join(p));
        tasks.push(Task::Locales(LocaleJob {
            input: base.join(input),
            out: base.join(out),
            module: l
                .prop_str("module")
                .map(str::to_string)
                .unwrap_or_else(|| "AppL10n".to_string()),
            package,
            raisin_package: l
                .prop_str("raisin-package")
                .map(str::to_string)
                .unwrap_or_else(|| top_rp.clone()),
            fallback: l
                .prop_str("fallback")
                .or_else(|| l.prop_str("default"))
                .unwrap_or("en")
                .to_string(),
            elyx_out,
        }));
    }
    for g in root.children_named("gen") {
        let input = g.arg_str(0).ok_or("`gen` needs an input path argument")?;
        let out = g
            .prop_str("out")
            .ok_or_else(|| format!("gen \"{}\": missing out=", input))?;
        let input_p = base.join(input);
        let package = g
            .prop_str("package")
            .map(str::to_string)
            .or_else(|| top_pkg.clone())
            .ok_or_else(|| {
                format!(
                    "gen \"{}\": missing package (set on `raisin-gen` or on the gen)",
                    input
                )
            })?;
        let (mode, mode_direct) = match g.prop_str("mode") {
            Some(m) => Mode::parse(m)?,
            None => (default_mode(&input_p), false),
        };
        let direct = mode_direct || g.prop_bool("direct").unwrap_or(top_direct);
        tasks.push(Task::Ui(Job {
            module: g
                .prop_str("module")
                .map(str::to_string)
                .unwrap_or_else(|| default_module(&input_p)),
            base_name: g.prop_str("base").map(str::to_string),
            input: input_p,
            out: base.join(out),
            package,
            raisin_package: g
                .prop_str("raisin-package")
                .map(str::to_string)
                .unwrap_or_else(|| top_rp.clone()),
            mode,
            direct,
        }));
    }
    if tasks.is_empty() {
        return Err(format!("{}: no `gen` or `locales` entries", path.display()));
    }
    Ok(tasks)
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let (mut input, mut out, mut module, mut base_name, mut package) =
        (None, None, None, None, None);
    let (mut mode, mut config, mut dir, mut out_dir, mut rpkg) = (None, None, None, None, None);
    let (mut locales_in, mut elyx_out, mut fallback) = (None, None, None);
    let (mut check, mut quiet, mut direct) = (false, false, false);
    while let Some(a) = args.next() {
        let mut val = |name: &str| -> Result<String, String> {
            args.next().ok_or_else(|| format!("{} needs a value", name))
        };
        let r: Result<(), String> = (|| {
            match a.as_str() {
                "-h" | "--help" => {
                    print!("{HELP}");
                    std::process::exit(0);
                }
                "--input" | "-i" => input = Some(val("--input")?),
                "--locales" => locales_in = Some(val("--locales")?),
                "--elyx-out" => elyx_out = Some(val("--elyx-out")?),
                "--fallback" => fallback = Some(val("--fallback")?),
                "--out" | "-o" => out = Some(val("--out")?),
                "--module" | "-m" => module = Some(val("--module")?),
                "--base" => base_name = Some(val("--base")?),
                "--package" | "-p" => package = Some(val("--package")?),
                "--mode" => mode = Some(val("--mode")?),
                "--direct" => direct = true,
                "--config" | "-c" => config = Some(val("--config")?),
                "--dir" => dir = Some(val("--dir")?),
                "--out-dir" => out_dir = Some(val("--out-dir")?),
                "--raisin-package" => rpkg = Some(val("--raisin-package")?),
                "--check" => check = true,
                "--quiet" | "-q" => quiet = true,
                other => return Err(format!("unknown argument '{}' (try --help)", other)),
            }
            Ok(())
        })();
        if let Err(e) = r {
            eprintln!("[raisin-gen] error: {}", e);
            return ExitCode::from(2);
        }
    }

    let built: Result<Vec<Task>, String> = (|| {
        if let Some(cfg) = &config {
            return jobs_from_config(Path::new(cfg), rpkg.as_deref(), direct);
        }
        let package_or = |what: &str| {
            package
                .clone()
                .ok_or_else(|| format!("--package is required for {}", what))
        };
        let raisin_package = rpkg
            .clone()
            .unwrap_or_else(|| DEFAULT_RAISIN_PKG.to_string());
        if let Some(loc_path) = &locales_in {
            let pkg = package_or("--locales")?;
            return Ok(vec![Task::Locales(LocaleJob {
                input: PathBuf::from(loc_path),
                out: PathBuf::from(out.clone().ok_or("--out is required for --locales")?),
                module: module.clone().unwrap_or_else(|| "AppL10n".to_string()),
                package: pkg,
                raisin_package,
                fallback: fallback.clone().unwrap_or_else(|| "en".to_string()),
                elyx_out: elyx_out.clone().map(PathBuf::from),
            })]);
        }
        if let Some(d) = &dir {
            let pkg = package_or("--dir")?;
            let od = PathBuf::from(out_dir.clone().ok_or("--out-dir is required with --dir")?);
            let mut files: Vec<PathBuf> = fs::read_dir(d)
                .map_err(|e| format!("cannot read dir '{}': {}", d, e))?
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.extension().and_then(|x| x.to_str()) == Some("kdl"))
                .filter(|p| {
                    !matches!(
                        p.file_name().and_then(|s| s.to_str()),
                        Some("manda.kdl" | "manda.lock.kdl" | "raisin.kdl" | "abi.kdl")
                    )
                })
                .collect();
            files.sort();
            if files.is_empty() {
                return Err(format!("no .kdl files in '{}'", d));
            }
            return Ok(files
                .into_iter()
                .map(|f| {
                    let stem = f
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("doc")
                        .to_string();
                    let (m, md) = match mode.as_deref().map(Mode::parse) {
                        Some(Ok(pair)) => pair,
                        _ => (default_mode(&f), false),
                    };
                    Task::Ui(Job {
                        out: od.join(format!("{}_gen.manda", stem)),
                        module: default_module(&f),
                        base_name: None,
                        mode: m,
                        direct: direct || md,
                        input: f,
                        package: pkg.clone(),
                        raisin_package: raisin_package.clone(),
                    })
                })
                .collect());
        }
        let input = PathBuf::from(
            input
                .clone()
                .ok_or("--input (or --config / --dir / --locales) is required")?,
        );
        let (m, md) = match &mode {
            Some(ms) => Mode::parse(ms)?,
            None => (default_mode(&input), false),
        };
        Ok(vec![Task::Ui(Job {
            out: PathBuf::from(out.clone().ok_or("--out is required")?),
            module: module
                .clone()
                .unwrap_or_else(|| default_module(&input)),
            base_name,
            package: package_or("--input")?,
            raisin_package,
            mode: m,
            direct: direct || md,
            input,
        })])
    })();

    let tasks = match built {
        Ok(j) => j,
        Err(e) => {
            eprintln!("[raisin-gen] error: {}", e);
            return ExitCode::from(2);
        }
    };

    let mut ok = true;
    for t in &tasks {
        let res = match t {
            Task::Ui(j) => run_job(j, check, quiet),
            Task::Locales(lj) => i18n::run_locale_job(lj, check, quiet),
        };
        match res {
            Ok(fresh) => ok &= fresh,
            Err(e) => {
                eprintln!("[raisin-gen] error: {}", e);
                ok = false;
            }
        }
    }
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}
