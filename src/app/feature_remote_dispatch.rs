//! Dispatch for the verbs that move a feature between machines. Split from
//! `feature_dispatch.rs`, which sits close to the commit hook's size limit.

use std::io;
use std::process::ExitCode;

use super::respond::{respond, respond_failure};
use crate::action::Ctx;
use crate::action::execute::pause;
use crate::action::feature::list as feature_list;
use crate::action::feature::remote::list as remote_list;
use crate::action::feature::remote::{pull, push};
use crate::action::feature::select::resolve_single_feature;
use crate::cli::root::{ExecutePauseArgs, FeaturePullArgs, FeaturePushArgs};

pub(super) fn dispatch_push(
    args: FeaturePushArgs,
    ctx: &Ctx,
    json: bool,
    stdout: &mut impl io::Write,
    stderr: &mut impl io::Write,
) -> ExitCode {
    match resolve_single_feature(ctx, args.feature, "Select a feature to push") {
        Ok(feature) => {
            let input = push::PushInput {
                feature,
                force: args.force,
            };
            respond(push::push(ctx, input), json, stdout, stderr)
        }
        Err(failure) => respond_failure(&failure, json, stdout, stderr),
    }
}

pub(super) fn dispatch_pull(
    args: FeaturePullArgs,
    ctx: &Ctx,
    json: bool,
    stdout: &mut impl io::Write,
    stderr: &mut impl io::Write,
) -> ExitCode {
    let input = pull::PullInput {
        feature: args.feature,
        force: args.force,
    };
    respond(pull::pull(ctx, input), json, stdout, stderr)
}

pub(super) fn dispatch_pause(
    args: ExecutePauseArgs,
    ctx: &Ctx,
    json: bool,
    stdout: &mut impl io::Write,
    stderr: &mut impl io::Write,
) -> ExitCode {
    match resolve_single_feature(ctx, args.feature, "Select a feature to pause execution") {
        Ok(feature) => {
            let input = pause::PauseInput {
                feature,
                summary: args.summary,
            };
            respond(pause::pause(ctx, input), json, stdout, stderr)
        }
        Err(failure) => respond_failure(&failure, json, stdout, stderr),
    }
}

/// `ivar feature list`, or with `--remote` the features on the hall remote.
pub(super) fn dispatch_list(
    remote: bool,
    ctx: &Ctx,
    json: bool,
    stdout: &mut impl io::Write,
    stderr: &mut impl io::Write,
) -> ExitCode {
    if remote {
        respond(remote_list::list(ctx), json, stdout, stderr)
    } else {
        respond(feature_list::list(ctx), json, stdout, stderr)
    }
}
