//! `televault` — Phase 1 command-line front end.
//!
//! Secrets: the password is read from an interactive prompt (no echo) or,
//! with `--password-stdin`, from the first line of standard input. It is
//! never accepted as a command-line argument (visible in process lists).

use std::io::BufRead;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use tv_core::{Error, JobId, Result, VersionId};
use tv_crypto::KdfParams;
use tv_engine::{control, Vault};
use tv_queue::Db;
use zeroize::Zeroizing;

#[derive(Parser)]
#[command(
    name = "televault",
    version,
    about = "TeleVault local backup engine (Phase 1)"
)]
struct Cli {
    /// Path to the TeleVault database.
    #[arg(long, global = true, default_value = "televault.db")]
    db: PathBuf,
    /// Read the password from the first line of stdin instead of prompting.
    #[arg(long, global = true)]
    password_stdin: bool,
    /// Use cheap Argon2id parameters. FOR AUTOMATED TESTS ONLY.
    #[arg(long, global = true, hide = true)]
    insecure_test_kdf: bool,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Create a new vault (master key protected by your password).
    Init,
    /// Add a local folder or external-drive folder as a backup destination.
    AddTarget {
        #[arg(long)]
        name: String,
        #[arg(long)]
        path: PathBuf,
        #[arg(long, default_value = "local", value_parser = ["local", "external_hdd"])]
        r#type: String,
        /// Chunk size in KiB (default 8192 = 8 MiB).
        #[arg(long, default_value_t = 8192)]
        chunk_kib: u64,
    },
    /// List destinations and their health.
    Targets,
    /// Scan a folder for new or changed files and queue backup jobs.
    Scan {
        dir: PathBuf,
    },
    /// Run all pending/retryable backup jobs.
    Run,
    /// Scan then run.
    Backup {
        dir: PathBuf,
    },
    /// Dashboard summary.
    Status,
    /// List backup jobs.
    Jobs,
    /// List file versions.
    Versions,
    Pause {
        job: String,
    },
    Resume {
        job: String,
    },
    Cancel {
        job: String,
    },
    Retry {
        job: String,
    },
    /// Restore one file version into a directory (verified, resumable).
    Restore {
        #[arg(long)]
        version: String,
        #[arg(long)]
        out: PathBuf,
    },
    /// Resume an interrupted restore job.
    RestoreResume {
        job: String,
    },
    /// Disaster recovery without a database: restore everything from a target folder.
    Recover {
        #[arg(long)]
        target_path: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
}

/// Password buffer that is wiped when dropped.
struct Secret(Zeroizing<Vec<u8>>);

fn read_password(cli: &Cli, prompt: &str) -> Result<Secret> {
    let raw = Zeroizing::new(if cli.password_stdin {
        let mut line = String::new();
        std::io::stdin().lock().read_line(&mut line)?;
        line
    } else {
        rpassword::prompt_password(prompt)?
    });
    let pw = raw.trim_end_matches(['\r', '\n']);
    if pw.is_empty() {
        return Err(Error::InvalidInput("empty password".into()));
    }
    Ok(Secret(Zeroizing::new(pw.as_bytes().to_vec())))
}

fn kdf(cli: &Cli) -> (KdfParams, bool) {
    if cli.insecure_test_kdf {
        (KdfParams::INSECURE_TEST_ONLY, true)
    } else {
        (KdfParams::DEFAULT, false)
    }
}

fn unlock(cli: &Cli) -> Result<Vault> {
    let pw = read_password(cli, "Vault password: ")?;
    Vault::unlock(&cli.db, &pw.0, kdf(cli).1)
}

fn human(n: u64) -> String {
    const U: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < 4 {
        v /= 1024.0;
        i += 1;
    }
    format!("{v:.1} {}", U[i])
}

fn print_jobs(db: &Db) -> Result<()> {
    println!(
        "{:<36}  {:<18}  {:>13}  {:<8}  ERROR",
        "JOB", "STATUS", "CHUNKS", "ATTEMPTS"
    );
    for j in db.backup_jobs()? {
        println!(
            "{:<36}  {:<18}  {:>6}/{:<6}  {:<8}  {}",
            j.id,
            j.status.as_str(),
            j.chunks_done,
            j.chunks_total,
            j.attempts,
            j.error_code.unwrap_or_default()
        );
    }
    Ok(())
}

fn run(cli: Cli) -> Result<()> {
    match &cli.cmd {
        Cmd::Init => {
            let pw = read_password(&cli, "New vault password: ")?;
            if !cli.password_stdin {
                let again = read_password(&cli, "Repeat password: ")?;
                if *again.0 != *pw.0 {
                    return Err(Error::InvalidInput("passwords do not match".into()));
                }
            }
            let (params, weak) = kdf(&cli);
            let v = Vault::init(&cli.db, &pw.0, params, weak)?;
            println!("Vault {} created at {}", v.vault_id(), cli.db.display());
            println!("IMPORTANT: if you forget this password, your backups cannot be decrypted by anyone.");
        }
        Cmd::AddTarget {
            name,
            path,
            r#type,
            chunk_kib,
        } => {
            let mut v = unlock(&cli)?;
            let id = v.add_local_target(name, path, r#type, chunk_kib * 1024)?;
            println!("Target {name} added: {id}");
        }
        Cmd::Targets => {
            let db = Db::open(&cli.db)?;
            for t in db.targets(false)? {
                println!(
                    "{}  {:<12} {:<20} chunk={} enabled={}",
                    t.id,
                    t.kind,
                    t.name,
                    human(t.chunk_size),
                    t.enabled
                );
            }
        }
        Cmd::Scan { dir } => {
            let mut v = unlock(&cli)?;
            let r = v.scan(dir)?;
            println!("{r:#?}");
        }
        Cmd::Run => {
            let mut v = unlock(&cli)?;
            let r = v.run_pending()?;
            println!("{r:#?}");
            print_jobs(v.db())?;
        }
        Cmd::Backup { dir } => {
            let mut v = unlock(&cli)?;
            let s = v.scan(dir)?;
            println!("{s:#?}");
            let r = v.run_pending()?;
            println!("{r:#?}");
            print_jobs(v.db())?;
        }
        Cmd::Status => {
            let db = Db::open(&cli.db)?;
            let versions = db.versions()?;
            let total: u64 = versions
                .iter()
                .filter(|v| v.dedup_of.is_none())
                .map(|v| v.file_size)
                .sum();
            let mut fully = 0;
            for v in &versions {
                let (req, done) = db.version_backup_status(&v.id)?;
                if req > 0 && done >= req {
                    fully += 1;
                }
            }
            let jobs = db.backup_jobs()?;
            let count = |s: &str| jobs.iter().filter(|j| j.status.as_str() == s).count();
            println!("File versions:          {}", versions.len());
            println!("Fully backed up+verified: {fully}");
            println!("Unique data size:       {}", human(total));
            println!("Jobs completed:         {}", count("Completed"));
            println!("Jobs pending:           {}", count("Pending"));
            println!("Jobs waiting storage:   {}", count("WaitingForStorage"));
            println!("Jobs failed:            {}", count("Failed"));
            println!("Jobs paused:            {}", count("Paused"));
        }
        Cmd::Jobs => print_jobs(&Db::open(&cli.db)?)?,
        Cmd::Versions => {
            let db = Db::open(&cli.db)?;
            for v in db.versions()? {
                let a = db.asset(&v.asset_id)?;
                let (req, done) = db.version_backup_status(&v.id)?;
                println!(
                    "{}  v{}  {:>10}  {}/{} targets verified  {}{}",
                    v.id,
                    v.version_number,
                    human(v.file_size),
                    done,
                    req,
                    a.original_name,
                    if v.dedup_of.is_some() {
                        "  (dedup)"
                    } else {
                        ""
                    }
                );
            }
        }
        Cmd::Pause { job } => control::pause(&mut Db::open(&cli.db)?, &JobId::parse(job)?)?,
        Cmd::Resume { job } => control::resume(&mut Db::open(&cli.db)?, &JobId::parse(job)?)?,
        Cmd::Cancel { job } => control::cancel(&mut Db::open(&cli.db)?, &JobId::parse(job)?)?,
        Cmd::Retry { job } => control::retry(&mut Db::open(&cli.db)?, &JobId::parse(job)?)?,
        Cmd::Restore { version, out } => {
            let mut v = unlock(&cli)?;
            let (job, r) = v.restore(&VersionId::parse(version)?, out)?;
            let f = r.inspect_err(|_e| {
                eprintln!("restore job {job} stopped; resume with `restore-resume {job}`");
            })?;
            println!(
                "Restored and verified: {} ({} bytes, sha256 {})",
                f.path.display(),
                f.size,
                f.sha256
            );
        }
        Cmd::RestoreResume { job } => {
            let mut v = unlock(&cli)?;
            let f = v.run_restore_job(&JobId::parse(job)?)?;
            println!(
                "Restored and verified: {} ({} bytes, sha256 {})",
                f.path.display(),
                f.size,
                f.sha256
            );
        }
        Cmd::Recover { target_path, out } => {
            let pw = read_password(&cli, "Vault password: ")?;
            let r = tv_engine::recover_from_local_target(target_path, &pw.0, out, kdf(&cli).1)?;
            for p in &r.restored {
                println!("recovered  {}", p.display());
            }
            for (m, e) in &r.failed {
                println!("FAILED     {m}: {e}");
            }
            println!("{} recovered, {} failed", r.restored.len(), r.failed.len());
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error [{}]: {e}", e.code().as_str());
            ExitCode::FAILURE
        }
    }
}
