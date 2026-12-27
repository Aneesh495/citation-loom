//! Offline command line for exact chronological integer-symbol paths.
#[path = "../../src/temporal_path_study.rs"]
mod temporal_path_study;
use std::fmt::Write as _;
use std::io::{self, Read};
use temporal_path_study::{
    chronological_counts, event_support, rank_path, unrank_path, CountResult,
    Event, StudyError, TemporalCertificate, MAX_EVENTS, MAX_HOPS, MAX_WORK,
};

const HEADER: &str = "TEMPORAL-PATH-CERTIFICATE-V1";
const MAX_TEXT: u64 = 2_000_000;
type Cli<T> = Result<T, String>;

fn num<T: std::str::FromStr>(s: &str) -> Cli<T> {
    s.parse().map_err(|_| "expected integer".into())
}
fn event(s: &str) -> Cli<Event> {
    let fields: Vec<_> = s.split(':').collect();
    match fields.as_slice() {
        [tick, from, to] => Ok(Event {
            tick: num(tick)?, from: num(from)?, to: num(to)?,
        }),
        _ => Err("expected tick:from:to".into()),
    }
}
fn render(e: Event) -> String {
    format!("{}:{}:{}", e.tick, e.from, e.to)
}
fn events(s: &str) -> Cli<Vec<Event>> {
    if s == "-" { return Ok(Vec::new()); }
    let values = s.split(',').map(event).collect::<Cli<Vec<_>>>()?;
    if values.len() > MAX_EVENTS { return Err("too many formal events".into()); }
    Ok(values)
}
fn render_events(values: &[Event]) -> String {
    if values.is_empty() { "-".into() }
    else { values.iter().map(|&e| render(e)).collect::<Vec<_>>().join(",") }
}
fn domain<T>(r: Result<T, StudyError>) -> Cli<T> {
    r.map_err(|_| "outside finite study domain or inconsistent witness".into())
}
fn poly(xs: &[u128]) -> String {
    xs.iter().map(u128::to_string).collect::<Vec<_>>().join(" ")
}
fn encode(c: &TemporalCertificate) -> String {
    let mut out = String::new();
    writeln!(&mut out, "{HEADER}").unwrap();
    writeln!(&mut out, "{} {} {} {} {}", c.labels, c.source, c.target, c.hops, c.events.len()).unwrap();
    for &e in &c.events { writeln!(&mut out, "{}", render(e)).unwrap(); }
    for table in [&c.prefixes, &c.suffixes] {
        for stage in table {
            for row in stage { writeln!(&mut out, "{}", poly(row)).unwrap(); }
        }
    }
    for (e, mass) in &c.support { writeln!(&mut out, "{} {}", render(*e), mass).unwrap(); }
    out
}
fn next<'a>(it: &mut impl Iterator<Item=&'a str>) -> Cli<&'a str> {
    it.next().ok_or_else(|| "incomplete certificate".into())
}
fn table<'a>(it: &mut impl Iterator<Item=&'a str>, labels: u8, hops: usize)
    -> Cli<Vec<Vec<Vec<u128>>>>
{
    let mut result = Vec::with_capacity(65);
    for _ in 0..65 {
        let mut stage = Vec::with_capacity(labels as usize);
        for _ in 0..labels {
            let mut row = Vec::with_capacity(hops + 1);
            for _ in 0..=hops { row.push(num(next(it)?)?); }
            stage.push(row);
        }
        result.push(stage);
    }
    Ok(result)
}
fn decode(text: &str) -> Cli<TemporalCertificate> {
    let mut it = text.split_whitespace();
    if next(&mut it)? != HEADER { return Err("invalid receipt header".into()); }
    let labels: u8 = num(next(&mut it)?)?;
    let source: u8 = num(next(&mut it)?)?;
    let target: u8 = num(next(&mut it)?)?;
    let hops: usize = num(next(&mut it)?)?;
    let count: usize = num(next(&mut it)?)?;
    if !(2..=16).contains(&labels) || source >= labels || target >= labels ||
       hops > MAX_HOPS || count > MAX_EVENTS {
        return Err("invalid receipt dimensions".into());
    }
    let mut events = Vec::with_capacity(count);
    for _ in 0..count { events.push(event(next(&mut it)?)?); }
    let prefixes = table(&mut it, labels, hops)?;
    let suffixes = table(&mut it, labels, hops)?;
    let mut support = Vec::with_capacity(count);
    for _ in 0..count { support.push((event(next(&mut it)?)?, num(next(&mut it)?)?)); }
    if it.next().is_some() { return Err("trailing receipt values".into()); }
    let cert = TemporalCertificate { labels, source, target, hops, events, prefixes, suffixes, support };
    if encode(&cert) != text { return Err("noncanonical receipt text".into()); }
    Ok(cert)
}
fn read_text() -> Cli<String> {
    let mut bytes = Vec::new();
    io::stdin().take(MAX_TEXT + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_TEXT { return Err("receipt too large".into()); }
    String::from_utf8(bytes).map_err(|_| "receipt must be UTF-8".into())
}
fn run(args: &[String]) -> Cli<String> {
    match args {
        [op] if op == "verify" => {
            Ok(poly(&domain(decode(&read_text()?)?.verify())?))
        }
        [op, l, s, t, h, e] if op == "certify" => {
            let cert = domain(TemporalCertificate::produce(num(l)?, &events(e)?, num(s)?, num(t)?, num(h)?))?;
            domain(cert.verify())?;
            Ok(encode(&cert))
        }
        [op,l,s,t,h,b,e] if op == "count" => {
            let budget = num(b)?;
            match domain(chronological_counts(num(l)?, &events(e)?, num(s)?, num(t)?, num(h)?, budget))? {
                CountResult::Exact { coefficients, transitions } => Ok(format!("exact {transitions} {}", poly(&coefficients))),
                CountResult::Unknown { required } => Ok(format!("unknown {required}")),
            }
        }
        [op,l,s,t,e,p] if op == "rank" => {
            Ok(domain(rank_path(num(l)?, &events(e)?, num(s)?, num(t)?, &events(p)?))?
                .map_or_else(|| "none".into(), |x| x.to_string()))
        }
        [op,l,s,t,h,i,e] if op == "unrank" => {
            Ok(domain(unrank_path(num(l)?, &events(e)?, num(s)?, num(t)?, num(h)?, num(i)?))?
                .map_or_else(|| "none".into(), |v| render_events(&v)))
        }
        [op,l,s,t,h,e] if op == "support" => {
            let rows = domain(event_support(num(l)?, &events(e)?, num(s)?, num(t)?, num(h)?))?;
            Ok(rows.iter().map(|(event,mass)| format!("{} {}", render(*event),mass)).collect::<Vec<_>>().join("\n"))
        }
        _ => Err(format!("usage: count LABELS SOURCE TARGET HOPS BUDGET EVENTS (budget ≤ {MAX_WORK}); rank LABELS SOURCE TARGET EVENTS PATH; unrank LABELS SOURCE TARGET HOPS ORDINAL EVENTS; support|certify LABELS SOURCE TARGET HOPS EVENTS; verify (stdin)")),
    }
}
fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(value) => if value.ends_with('\n') { print!("{value}"); } else { println!("{value}"); },
        Err(error) => { eprintln!("{error}"); std::process::exit(2); }
    }
}
