//! Emit fixed synthetic response projections for the independent Node comparison.

#[path = "../http/cache.rs"]
pub mod canonical_http_cache;

pub mod http {
    pub use crate::canonical_http_cache as cache;
}

#[path = "mod.rs"]
mod discovery;

use discovery::assetlinks;
use discovery::robots::{PolicyFields, RobotsRequest};
use std::io::{self, Write};

// emit the complete bytes under one fixed fixture grammar
fn main() -> io::Result<()> {
    let mut output = io::stdout().lock();
    // evaluate each frozen case with no database or network capability
    for line in include_str!("robots_cases.tsv").lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        let [name, method, target, ai, path_list] = fields.as_slice() else {
            panic!("invalid robot fixture record");
        };
        let paths: Vec<_> = path_list
            .split('|')
            .filter(|part| *part != "~")
            .map(|part| (part != "!").then_some(part))
            .collect();
        let response = RobotsRequest::recognize(method, target)
            .unwrap()
            .respond::<()>(
                Ok(PolicyFields {
                    ai_crawlers: (*ai != "-").then_some(ai),
                    disallow_paths: (*path_list != "-").then_some(&paths),
                }),
                Ok(()),
            )
            .unwrap();
        writeln!(
            output,
            "{name}\t{}\t{}\t{}",
            response.content_type,
            response.cache_control.unwrap_or("-"),
            response.content_length,
        )?;
        output.write_all(response.body.as_bytes())?;
        writeln!(output)?;
    }
    // compare the fixed assetlinks unit without exposing an app listener
    for line in include_str!("assetlinks_cases.tsv").lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        let [name, method, target] = fields.as_slice() else {
            panic!("invalid assetlinks fixture record");
        };
        let response = assetlinks::get_assetlinks(method, target).unwrap();
        writeln!(
            output,
            "{name}\t{}\t{}\t{}\t{}",
            response.content_type,
            response.cache_control.unwrap_or("-"),
            response.content_length,
            response.etag
        )?;
        writeln!(output, "{}", response.body)?;
    }
    Ok(())
}
