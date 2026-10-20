//! `agent-lore`: the MCP server for agent harnesses, and a command line for
//! the people and scripts looking after memory (RFC 0001 step 3).

mod args;
mod mcp;
mod show;

use std::process::ExitCode;

use std::time::Duration;

use agent_lore::{
    Filter, Kind, Lore, PackRequest, PgStore, Policy, Revision, Scope, SqliteStore, Store, Trust,
    Write,
};
use tokio::runtime::Runtime;

use args::Args;

const HELP: &str = "agent-lore: memory for agents

Every command takes --db, a SQLite file or a postgres:// URL (or the
environment variable AGENT_LORE_DB). Commands that read take one or more
--scope; commands that write take exactly one.

  mcp       --scope S [--read S]... [--trust trusted|untrusted] [--source NAME]
            [--max-remembers N]
            Serve memory_remember, memory_recall and memory_forget over MCP on
            standard input and output. The agent writes to --scope and reads it
            and every --read. Records are untrusted unless --trust trusted.
  remember  --scope S --kind fact|lesson|preference|episode [--trust T]
            [--thread T] [--source NAME] [--replaces ID] TEXT
  recall    --scope S... [--limit N] QUERY
  find      --scope S... [--limit N] QUERY
            As recall, but counts nothing as used: for looking, not for a run.
  list      --scope S... [--kind K]... [--thread T] [--before ID] [--limit N]
  get       --scope S... ID
  revise    --scope S [--trust T] [--by NAME] ID TEXT
  relabel   --scope S --trust trusted|untrusted [--by NAME] ID
            Change only a record's trust label, as a new version.
  forget    --scope S [--by NAME] ID
  versions  --scope S ID
  promote   --scope S --to S [--by NAME] ID
            Copy a trusted record into a wider scope, linked back to it.
  similar   --scope S --in S... [--limit N] ID
            Records in the --in scopes that say nearly what this one says.
  pack      --scope S... --task TEXT [--thread T] [--budget N] [--run NAME]
            Print the memory pack's text, for a hook to put before a session.
  pack-of   --scope S... RUN
  tidy      --scope S [--episode-days N] [--keep-episodes N] [--max-records N]
            [--by NAME]
            Forget episodes not used for N days (30) beyond each thread's
            newest N (20), then the least used past N records (1000).
  tidy-preview  the same flags but --by: list what tidy would forget.
  export    --scope S...
            Every record, one JSON object per line.
  migrate   [--grant ROLE]
            Install or update the schema on Postgres, as the owning role, and
            grant ROLE what it needs. A SQLite file is updated when opened.
";

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            // The library's errors already begin "agent-lore: ".
            if e.starts_with("agent-lore: ") {
                eprintln!("{e}");
            } else {
                eprintln!("agent-lore: {e}");
            }
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let args = Args::parse(std::env::args().skip(1))?;
    if args.command == "help" {
        print!("{HELP}");
        return Ok(());
    }
    let db = match args.one("db") {
        Some(db) => db.to_string(),
        None => std::env::var("AGENT_LORE_DB")
            .map_err(|_| "say where memory is kept: --db FILE or URL, or AGENT_LORE_DB")?,
    };
    // One thread is enough: the program serves one session or one command.
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("starting: {e}"))?;
    let postgres = db.starts_with("postgres://") || db.starts_with("postgresql://");
    if args.command == "migrate" {
        return migrate(&rt, &args, &db, postgres);
    }
    // `Lore` is generic over its store, so each store gets its own copy of
    // the commands, chosen once here.
    if postgres {
        let config: tokio_postgres::Config = db.parse().map_err(|e| format!("--db: {e}"))?;
        let manager = deadpool_postgres::Manager::new(config, tokio_postgres::NoTls);
        let pool = deadpool_postgres::Pool::builder(manager)
            .max_size(4)
            .build()
            .map_err(|e| format!("--db: {e}"))?;
        command(&rt, &Lore::new(PgStore::new(pool)), &args)
    } else {
        let store = SqliteStore::open(&db).map_err(|e| e.to_string())?;
        command(&rt, &Lore::new(store), &args)
    }
}

fn command<S: Store>(rt: &Runtime, lore: &Lore<S>, args: &Args) -> Result<(), String> {
    match args.command.as_str() {
        "mcp" => {
            args.only(&["db", "scope", "read", "trust", "source", "max-remembers"])?;
            let config = mcp::Config {
                scope: one_scope(args)?,
                reads: scopes_of(args.all("read"))?,
                trust: trust(args)?,
                source: args.one("source").map(str::to_string),
                max_remembers: args.number("max-remembers")?.unwrap_or(20),
            };
            mcp::serve(rt, lore, &config)
        }
        "remember" => rt.block_on(remember(lore, args)),
        "recall" => rt.block_on(recall(lore, args)),
        "find" => rt.block_on(find(lore, args)),
        "relabel" => rt.block_on(relabel(lore, args)),
        "tidy" => rt.block_on(tidy(lore, args, false)),
        "tidy-preview" => rt.block_on(tidy(lore, args, true)),
        "list" => rt.block_on(list(lore, args)),
        "get" => rt.block_on(get(lore, args)),
        "revise" => rt.block_on(revise(lore, args)),
        "forget" => rt.block_on(forget(lore, args)),
        "versions" => rt.block_on(versions(lore, args)),
        "promote" => rt.block_on(promote(lore, args)),
        "similar" => rt.block_on(similar(lore, args)),
        "pack" => rt.block_on(pack(lore, args)),
        "pack-of" => rt.block_on(pack_of(lore, args)),
        "export" => rt.block_on(export(lore, args)),
        other => Err(format!("no command {other:?}; see agent-lore help")),
    }
}

async fn remember<S: Store>(lore: &Lore<S>, args: &Args) -> Result<(), String> {
    args.only(&[
        "db", "scope", "kind", "trust", "thread", "source", "replaces",
    ])?;
    let kind = Kind::parse(args.required("kind")?)
        .ok_or("--kind is fact, lesson, preference or episode")?;
    let write = Write {
        trust: trust(args)?,
        thread: args.one("thread").map(str::to_string),
        source: args.one("source").map(str::to_string),
        replaces: args.number("replaces")?,
        ..Write::new(kind, args.positional_one("the text")?)
    };
    let done = lore
        .remember(&one_scope(args)?, write)
        .await
        .map_err(|e| e.to_string())?;
    let status = if done.created { "created" } else { "existing" };
    println!("{}\t{status}", done.record.id);
    Ok(())
}

async fn recall<S: Store>(lore: &Lore<S>, args: &Args) -> Result<(), String> {
    args.only(&["db", "scope", "limit"])?;
    let limit = args.number("limit")?.unwrap_or(10);
    let found = lore
        .recall(&scopes(args)?, args.positional_one("a query")?, limit)
        .await
        .map_err(|e| e.to_string())?;
    for r in &found {
        println!("{}", show::row(r));
    }
    Ok(())
}

async fn find<S: Store>(lore: &Lore<S>, args: &Args) -> Result<(), String> {
    args.only(&["db", "scope", "limit"])?;
    let limit = args.number("limit")?.unwrap_or(10);
    let found = lore
        .find(&scopes(args)?, args.positional_one("a query")?, limit)
        .await
        .map_err(|e| e.to_string())?;
    for r in &found {
        println!("{}", show::row(r));
    }
    Ok(())
}

async fn relabel<S: Store>(lore: &Lore<S>, args: &Args) -> Result<(), String> {
    args.only(&["db", "scope", "trust", "by"])?;
    let id = id(args.positional_one("a record's id")?)?;
    // Required here, unlike elsewhere: relabelling is saying which.
    let trust = Trust::parse(args.required("trust")?).ok_or("--trust is trusted or untrusted")?;
    let r = lore
        .relabel(&one_scope(args)?, id, trust, args.one("by"))
        .await
        .map_err(|e| e.to_string())?;
    println!("{}", show::row(&r));
    Ok(())
}

/// `tidy`, or with `preview`, `tidy-preview`: one line per record, the
/// reason first.
async fn tidy<S: Store>(lore: &Lore<S>, args: &Args, preview: bool) -> Result<(), String> {
    let mut allowed = vec![
        "db",
        "scope",
        "episode-days",
        "keep-episodes",
        "max-records",
    ];
    if !preview {
        allowed.push("by");
    }
    args.only(&allowed)?;
    let defaults = Policy::default();
    let policy = Policy {
        episode_age: match args.number::<u64>("episode-days")? {
            Some(days) => Duration::from_secs(days * 24 * 60 * 60),
            None => defaults.episode_age,
        },
        keep_episodes: args
            .number("keep-episodes")?
            .unwrap_or(defaults.keep_episodes),
        max_records: args.number("max-records")?.unwrap_or(defaults.max_records),
    };
    let scope = one_scope(args)?;
    let gone = if preview {
        lore.tidy_preview(&scope, &policy).await
    } else {
        lore.tidy(&scope, &policy, args.one("by")).await
    }
    .map_err(|e| e.to_string())?;
    for t in &gone {
        println!("{}\t{}", t.reason.as_str(), show::row(&t.record));
    }
    let verb = if preview { "would forget" } else { "forgot" };
    eprintln!("{verb} {} record(s)", gone.len());
    Ok(())
}

async fn list<S: Store>(lore: &Lore<S>, args: &Args) -> Result<(), String> {
    args.only(&["db", "scope", "kind", "thread", "before", "limit"])?;
    let kinds = args
        .all("kind")
        .into_iter()
        .map(|k| Kind::parse(k).ok_or(format!("no kind {k:?}")))
        .collect::<Result<Vec<_>, _>>()?;
    let filter = Filter {
        kinds,
        thread: args.one("thread").map(str::to_string),
        before: args.number("before")?,
        limit: args.number("limit")?.unwrap_or(50),
    };
    let records = lore
        .list(&scopes(args)?, &filter)
        .await
        .map_err(|e| e.to_string())?;
    for r in &records {
        println!("{}", show::row(r));
    }
    Ok(())
}

async fn get<S: Store>(lore: &Lore<S>, args: &Args) -> Result<(), String> {
    args.only(&["db", "scope"])?;
    let id = id(args.positional_one("a record's id")?)?;
    match lore
        .get(&scopes(args)?, id)
        .await
        .map_err(|e| e.to_string())?
    {
        Some(r) => {
            println!("{}", show::row(&r));
            if let Some(by) = r.replaced_by {
                println!("replaced by {by}");
            }
            Ok(())
        }
        None => Err(format!("no record {id} in these scopes")),
    }
}

async fn revise<S: Store>(lore: &Lore<S>, args: &Args) -> Result<(), String> {
    args.only(&["db", "scope", "trust", "by"])?;
    let [id, text] = args.positional.as_slice() else {
        return Err("revise needs a record's id and its new text".to_string());
    };
    let revision = Revision {
        text: text.clone(),
        trust: trust(args)?,
        by: args.one("by").map(str::to_string),
    };
    let r = lore
        .revise(&one_scope(args)?, self::id(id)?, revision)
        .await
        .map_err(|e| e.to_string())?;
    println!("{}", show::row(&r));
    Ok(())
}

async fn forget<S: Store>(lore: &Lore<S>, args: &Args) -> Result<(), String> {
    args.only(&["db", "scope", "by"])?;
    let id = id(args.positional_one("a record's id")?)?;
    lore.forget(&one_scope(args)?, id, args.one("by"))
        .await
        .map_err(|e| e.to_string())?;
    println!("{id}\tforgotten");
    Ok(())
}

async fn versions<S: Store>(lore: &Lore<S>, args: &Args) -> Result<(), String> {
    args.only(&["db", "scope"])?;
    let id = id(args.positional_one("a record's id")?)?;
    let versions = lore
        .versions(&one_scope(args)?, id)
        .await
        .map_err(|e| e.to_string())?;
    for v in &versions {
        println!(
            "v{}\t{}\t{}\t{}\t{}",
            v.version,
            v.trust.as_str(),
            show::utc(v.written_at),
            v.written_by.as_deref().unwrap_or("-"),
            v.text
                .as_deref()
                .map(show::one_line)
                .unwrap_or("(forgotten)".to_string())
        );
    }
    Ok(())
}

async fn promote<S: Store>(lore: &Lore<S>, args: &Args) -> Result<(), String> {
    args.only(&["db", "scope", "to", "by"])?;
    let id = id(args.positional_one("a record's id")?)?;
    let to = Scope::new(args.required("to")?).map_err(|e| e.to_string())?;
    let done = lore
        .promote(&one_scope(args)?, id, &to, args.one("by"))
        .await
        .map_err(|e| e.to_string())?;
    let status = if done.created { "created" } else { "existing" };
    println!("{}\t{status}", done.record.id);
    Ok(())
}

async fn similar<S: Store>(lore: &Lore<S>, args: &Args) -> Result<(), String> {
    args.only(&["db", "scope", "in", "limit"])?;
    let id = id(args.positional_one("a record's id")?)?;
    let others = scopes_of(args.all("in"))?;
    if others.is_empty() {
        return Err("similar needs --in, the scopes to look in".to_string());
    }
    let found = lore
        .similar(
            &one_scope(args)?,
            id,
            &others,
            args.number("limit")?.unwrap_or(10),
        )
        .await
        .map_err(|e| e.to_string())?;
    for r in &found {
        println!("{}", show::row(r));
    }
    Ok(())
}

async fn pack<S: Store>(lore: &Lore<S>, args: &Args) -> Result<(), String> {
    args.only(&["db", "scope", "task", "thread", "budget", "run"])?;
    let request = PackRequest {
        thread: args.one("thread").map(str::to_string),
        run: args.one("run").map(str::to_string),
        budget: args.number("budget")?.unwrap_or(agent_lore::DEFAULT_BUDGET),
        ..PackRequest::new(args.required("task")?)
    };
    let pack = lore
        .pack(&scopes(args)?, &request)
        .await
        .map_err(|e| e.to_string())?;
    // The text alone on standard output, for a hook to pass on; the count
    // on standard error, for the person running it.
    print!("{}", pack.text);
    eprintln!(
        "{} records, {} tokens{}{}",
        pack.records.len(),
        pack.tokens,
        if pack.untrusted {
            ", some untrusted"
        } else {
            ""
        },
        pack.log
            .map(|id| format!(", logged as pack {id}"))
            .unwrap_or_default()
    );
    Ok(())
}

async fn pack_of<S: Store>(lore: &Lore<S>, args: &Args) -> Result<(), String> {
    args.only(&["db", "scope"])?;
    let run = args.positional_one("a run")?;
    let logs = lore
        .pack_of(&scopes(args)?, run)
        .await
        .map_err(|e| e.to_string())?;
    for log in &logs {
        println!(
            "pack {}\trun {}\t{}\t{} tokens\t{}\tsha256 {}",
            log.id,
            log.run,
            show::utc(log.created_at),
            log.tokens,
            if log.untrusted {
                "untrusted"
            } else {
                "trusted"
            },
            log.hash
        );
        for e in &log.entries {
            println!(
                "  {}\t{}\tv{}\t{}\t{}\t{}",
                e.part.as_str(),
                e.record_id,
                e.version,
                e.kind.as_str(),
                e.trust.as_str(),
                e.text
                    .as_deref()
                    .map(show::one_line)
                    .unwrap_or("(forgotten)".to_string())
            );
        }
    }
    Ok(())
}

async fn export<S: Store>(lore: &Lore<S>, args: &Args) -> Result<(), String> {
    args.only(&["db", "scope"])?;
    let scopes = scopes(args)?;
    let mut before = None;
    // A page at a time, newest first, until a page comes back short.
    loop {
        let filter = Filter {
            before,
            limit: agent_lore::MAX_LIMIT,
            ..Filter::default()
        };
        let page = lore
            .list(&scopes, &filter)
            .await
            .map_err(|e| e.to_string())?;
        for r in &page {
            println!("{}", show::record_json(r));
        }
        match page.last() {
            Some(last) if page.len() == agent_lore::MAX_LIMIT => before = Some(last.id),
            _ => return Ok(()),
        }
    }
}

fn migrate(rt: &Runtime, args: &Args, db: &str, postgres: bool) -> Result<(), String> {
    args.only(&["db", "grant"])?;
    if !postgres {
        SqliteStore::open(db).map_err(|e| e.to_string())?;
        println!("{db} is up to date");
        return Ok(());
    }
    rt.block_on(async {
        let (mut client, connection) = tokio_postgres::connect(db, tokio_postgres::NoTls)
            .await
            .map_err(|e| format!("--db: {e}"))?;
        // tokio-postgres hands back the connection to be driven separately.
        tokio::spawn(connection);
        agent_lore::migrate(&mut client)
            .await
            .map_err(|e| e.to_string())?;
        if let Some(role) = args.one("grant") {
            client
                .batch_execute(&agent_lore::grant_sql(role))
                .await
                .map_err(|e| format!("granting {role}: {e}"))?;
        }
        println!("schema at version {}", agent_lore::SCHEMA_VERSION);
        Ok(())
    })
}

/// The one scope a write goes to.
fn one_scope(args: &Args) -> Result<Scope, String> {
    match args.all("scope").as_slice() {
        [one] => Scope::new(one).map_err(|e| e.to_string()),
        [] => Err(format!("{} needs --scope", args.command)),
        _ => Err(format!("{} writes to one --scope", args.command)),
    }
}

/// The scopes a read draws on, the first the narrowest.
fn scopes(args: &Args) -> Result<Vec<Scope>, String> {
    let named = args.all("scope");
    if named.is_empty() {
        return Err(format!("{} needs --scope", args.command));
    }
    scopes_of(named)
}

fn scopes_of(names: Vec<&str>) -> Result<Vec<Scope>, String> {
    names
        .into_iter()
        .map(|n| Scope::new(n).map_err(|e| e.to_string()))
        .collect()
}

/// --trust, untrusted unless said otherwise (ADR 0002).
fn trust(args: &Args) -> Result<Trust, String> {
    match args.one("trust") {
        None => Ok(Trust::Untrusted),
        Some(t) => Trust::parse(t).ok_or(format!("--trust is trusted or untrusted, not {t:?}")),
    }
}

fn id(text: &str) -> Result<i64, String> {
    text.parse()
        .map_err(|_| format!("a record's id is a number, not {text:?}"))
}
