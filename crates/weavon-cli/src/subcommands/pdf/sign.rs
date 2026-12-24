//! `weavon pdf sign`, PAdES signatures of level B-B.

mod ecdsa;
mod key;

use crate::Result;
use std::path::Path;

use weavon::shared::sha256_hex;
use weavon_trust::{
    CheckLimits, CheckOptions, SignatureDraft, SigningPolicy, Verdict, check_signatures,
};

use super::MAX_BYTES;
use super::edit::{failed, limits};
use super::flags::usage;
use crate::subcommands::args::{Arg, Args};
use crate::subcommands::check::current_time;
use crate::subcommands::publish::{Destination, Wording, read};

const WORDING: Wording = Wording {
    error: failed,
    not_saved: text_id!("The saved file is not the same as the signed PDF."),
    undo_not_saved: text_id!("The undo copy is not the same as the input."),
    input_changed: text_id!("The source changed before replacement."),
    #[cfg(unix)]
    sync_error_names_folder: true,
};

#[derive(Default)]
struct Options<'a> {
    file: Option<&'a str>,
    key: Option<&'a str>,
    certificates: Option<&'a str>,
    field: Option<&'a str>,
    reason: Option<&'a str>,
    output: Option<&'a str>,
    expected: Option<&'a str>,
    in_place: bool,
    policy: SigningPolicy,
}

#[cold]
#[inline(never)]
fn parse(args: &[String]) -> Result<Options<'_>> {
    let mut args = Args::new(
        "pdf sign",
        const { text_id!("key cert field reason allow-p256 output in-place expect-sha256 help") },
        args,
    );
    let mut options = Options::default();
    while let Some(arg) = args.next_arg() {
        let (name, inline) = match arg {
            Arg::Option(name, inline) => (name, inline),
            Arg::Positional(file) if options.file.is_none() => {
                options.file = Some(file);
                continue;
            }
            Arg::Positional(extra) => return Err(args.extra(extra)),
        };
        let text = match name {
            "--in-place" | "--allow-p256" => {
                args.flag(name, inline)?;
                match name {
                    "--in-place" => options.in_place = true,
                    _ => options.policy.allow_p256 = true,
                }
                continue;
            }
            "--key" => &mut options.key,
            "--cert" => &mut options.certificates,
            "--field" => &mut options.field,
            "--reason" => &mut options.reason,
            "-o" | "--output" => &mut options.output,
            "--expect-sha256" => &mut options.expected,
            _ => return Err(args.unknown(name)),
        };
        *text = Some(args.text(name, inline)?);
    }
    Ok(options)
}

#[cold]
#[inline(never)]
pub(super) fn run(args: &[String]) -> Result<i32> {
    let options = parse(args)?;
    let (Some(file), Some(key)) = (&options.file, &options.key) else {
        return Err(usage());
    };
    let input = Path::new(file);
    let expected = options.expected;
    let dest = match (options.in_place, &options.output, expected) {
        (true, None, Some(hash)) => Destination::Replace(hash),
        (true, _, _) => {
            return Err(opt_err!(
                "Use --in-place with --expect-sha256 and without -o."
            ));
        }
        (false, Some(out), _) => Destination::Copy(out.into()),
        (false, None, _) => Destination::Copy(input.with_extension("signed.pdf")),
    };
    let signer = key::Signer::read(key, options.certificates)?;
    if signer.is_p256() && !options.policy.allow_p256 {
        return Err(failed(cold!(
            "The key is on the curve P-256. Use a P-384 key, or give --allow-p256 when the receiver cannot check P-384"
        )));
    }
    let time = current_time()?;
    let (first, last) = signer.validity;
    if !(first..=last).contains(&time) {
        return Err(failed(cold!(
            "The certificate of the key is not valid at the time of the signature"
        )));
    }
    let source = read(input, MAX_BYTES)?;
    if expected.is_some_and(|hash| !sha256_hex(&source).eq_ignore_ascii_case(hash)) {
        return Err(failed(cold!("The SHA-256 digest does not match the file.")));
    }
    let limits = limits(false);
    let check = CheckOptions {
        limits: CheckLimits {
            cos: limits.clone(),
            ..CheckLimits::default()
        },
        ..CheckOptions::default()
    };
    let field = match options.field {
        Some(field) => field.to_owned(),
        None => free_field(&source, &check)?,
    };
    let mut draft = SignatureDraft::new(field, time);
    draft.reason = options.reason.map(str::to_owned);
    let signed = draft
        .prepare(&source, &limits)
        .and_then(|prepared| prepared.sign(&signer, options.policy))
        .map_err(failed)?;
    WORDING.publish(input, &source, signed.into(), &dest, &|saved| {
        let reports = check_signatures(&saved, &check).map_err(failed)?;
        let own = reports.iter().find(|report| report.field == draft.field);
        match own.map(|report| report.verdict()) {
            Some(Verdict::Valid) => Ok(()),
            _ => Err(failed(cold!("The new signature did not pass its check"))),
        }
    })?;
    Ok(0)
}

/// Returns the first name `Signature1`, `Signature2` and so on that no
/// signature has.
#[cold]
#[inline(never)]
fn free_field(file: &[u8], options: &CheckOptions<'_>) -> Result<String> {
    let reports = check_signatures(file, options).map_err(failed)?;
    let names = (1..=reports.len() + 1).map(|number| format!("Signature{number}"));
    let mut free = names.filter(|name| reports.iter().all(|report| report.field != *name));
    Ok(free.next().unwrap_or_default())
}
