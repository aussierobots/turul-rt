//! What the agent skill and AI catalog operations cost, first and repeated, with no runtime.
//!
//! `agent-workloads <skills directory> <catalog file> [repeats]`, both read from sibling checkouts. It prints a line for
//! each operation: `operation<TAB>first_ns<TAB>p50_ns<TAB>p99_ns`. The first figure is the operation's first run in the
//! process, with whatever the operating system already holds of the files: it is not a read from a cold disk.
//!
//! Discovery and directory validation read the file system. A server does both off its runtime's workers; here there is
//! no runtime, so they run where everything else does.

#![forbid(unsafe_code)]

use std::error::Error;
use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::time::Instant;

use turul_agent_skills::{
    Scope, ScopeKind, Skill, activation, discover, load_str, to_prompt, validate,
};
use turul_ai_catalog::canonical::to_canonical_vec;
use turul_ai_catalog::identity::{ArtifactType, EntryIdentifier};
use turul_ai_catalog::model::{AiCatalog, ArtifactSource, CatalogEntry};
use turul_ai_catalog::parse::parse;
use turul_ai_catalog::validate::validate as validate_catalog;

// No runtime here, so no runtime clock.
#[allow(clippy::disallowed_methods)]
fn measure<T>(name: &str, repeats: usize, mut operation: impl FnMut() -> T) {
    let timed = |operation: &mut dyn FnMut() -> T| {
        let began = Instant::now();
        black_box(operation());
        began.elapsed().as_nanos()
    };
    let first = timed(&mut operation);
    let mut taken: Vec<u128> = (0..repeats).map(|_| timed(&mut operation)).collect();
    taken.sort_unstable();
    let at = |percentile: usize| taken[(taken.len() - 1) * percentile / 100];
    println!("{name}\t{first}\t{}\t{}", at(50), at(99));
}

fn catalog_of(skills: &[Skill]) -> AiCatalog {
    AiCatalog::new(
        skills
            .iter()
            .map(|skill| {
                let name = skill.properties.name.as_str();
                CatalogEntry::new(
                    EntryIdentifier::new(format!("urn:air:example.invalid:skill:{name}")),
                    ArtifactType::AGENT_SKILLS_JSON,
                    ArtifactSource::Url(format!("https://example.invalid/skills/{name}")),
                )
            })
            .collect(),
    )
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut arguments = std::env::args().skip(1);
    let (Some(skills_at), Some(catalog_at)) = (arguments.next(), arguments.next()) else {
        return Err("give a skills directory and a catalog file".into());
    };
    let repeats = arguments.next().map_or(Ok(2000), |text| text.parse())?;
    if repeats == 0 {
        return Err("at least one repeat".into());
    }
    let scopes = [Scope {
        kind: ScopeKind::Project,
        root: PathBuf::from(&skills_at),
    }];
    println!("operation\tfirst_ns\tp50_ns\tp99_ns");

    measure("skills_discover", repeats, || {
        discover(&scopes).skills.len()
    });
    let skills = discover(&scopes).skills;
    let Some(skill) = skills.first() else {
        return Err("no skill found".into());
    };
    let Some(file) = skill.location() else {
        return Err("the skill has no file".into());
    };
    let Some(directory) = file.parent().map(Path::to_path_buf) else {
        return Err("the skill has no directory".into());
    };
    let text = std::fs::read_to_string(file)?;
    let name = skill.properties.name.as_str();
    if load_str(name, &text).is_err() {
        return Err("the skill does not load".into());
    }
    measure("skills_parse", repeats, || load_str(name, &text).is_ok());
    measure("skills_validate_directory", repeats, || {
        validate(&directory).len()
    });
    measure("skills_prompt", repeats, || to_prompt(&skills));
    measure("skills_activate", repeats, || activation(skill));
    measure("catalog_generate", repeats, || {
        to_canonical_vec(&catalog_of(&skills))
            .map(|bytes| bytes.len())
            .ok()
    });
    let document = std::fs::read(catalog_at)?;
    let catalog = parse(&document)?;
    measure("catalog_parse", repeats, || parse(&document).is_ok());
    measure("catalog_validate", repeats, || validate_catalog(&catalog));
    eprintln!(
        "skills {}, catalog bytes {}, entries {}",
        skills.len(),
        document.len(),
        catalog.entries.len()
    );
    Ok(())
}
