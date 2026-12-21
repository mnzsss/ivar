use std::io;
use std::process::ExitCode;

use super::respond::respond;
use crate::action::Ctx;
use crate::action::repo::{
    add, create as repo_create, list as repo_list, pull, remove, setup as repo_setup,
    upstream as repo_upstream, view as repo_view,
};
use crate::cli::root::RepoCommand;

pub(super) fn dispatch_repo(
    cmd: RepoCommand,
    ctx: &Ctx,
    json: bool,
    stdout: &mut impl io::Write,
    stderr: &mut impl io::Write,
) -> ExitCode {
    match cmd {
        RepoCommand::List => respond(repo_list::list(ctx), json, stdout, stderr),
        RepoCommand::Add(args) => respond(add::add(ctx, args.into()), json, stdout, stderr),
        RepoCommand::Create(args) => {
            respond(repo_create::create(ctx, args.into()), json, stdout, stderr)
        }
        RepoCommand::Remove(args) => {
            respond(remove::remove(ctx, args.into()), json, stdout, stderr)
        }
        RepoCommand::Pull(args) => respond(pull::pull(ctx, &args.into()), json, stdout, stderr),
        RepoCommand::Setup(args) => {
            respond(repo_setup::setup(ctx, args.into()), json, stdout, stderr)
        }
        RepoCommand::View(args) => respond(repo_view::view(ctx, args.into()), json, stdout, stderr),
        RepoCommand::Upstream(args) => respond(
            repo_upstream::upstream(ctx, args.into()),
            json,
            stdout,
            stderr,
        ),
    }
}
