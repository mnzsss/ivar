#!/bin/sh
printf '%s\n' "$*" >> "$GH_FAKE_LOG"

nl='
'

# `$1` as a JSON string body, in `escaped`: backslash, quote, tab, CR and
# newline escaped, and one trailing newline dropped. A loop of builtins, so
# only the first call forks, to spell a tab and a CR.
json_escape() {
  if [ -z "$tab" ]; then
    tab=$(printf '\t')
    cr=$(printf '\r')
  fi
  rest=$1
  case $rest in *"$nl") rest=${rest%"$nl"} ;; esac
  escaped=
  while [ -n "$rest" ]; do
    tail=${rest#?}
    char=${rest%"$tail"}
    rest=$tail
    case $char in
      \\) escaped="$escaped\\\\" ;;
      '"') escaped="$escaped\\\"" ;;
      "$tab") escaped="$escaped\\t" ;;
      "$cr") escaped="$escaped\\r" ;;
      "$nl") escaped="$escaped\\n" ;;
      *) escaped="$escaped$char" ;;
    esac
  done
}

# The first line of `$2` that contains `$1`, in `record`; `grep -F | head -n 1`
# without the forks.
first_line_with() {
  record=
  while IFS= read -r line || [ -n "$line" ]; do
    case $line in
      *"$1"*) record=$line; return ;;
    esac
  done < "$2"
}

next_comment_id() {
  seq=$(( $(cat "$GH_FAKE_STATE.comment_seq" 2>/dev/null || echo 0) + 1 ))
  printf '%s\n' "$seq" > "$GH_FAKE_STATE.comment_seq"
  printf 'IC_%s' "$seq"
}

# Fields are `|`-separated in the state files, so a stored `|` would corrupt them.
reject_pipe() {
  case "$1" in
    *'|'*) printf 'fake gh cannot store a value containing |: %s\n' "$1" >&2; exit 1 ;;
  esac
}

login="${FAKE_GH_LOGIN:-acme}"

if [ "$1" = "api" ] && [ "$2" = "user" ]; then
  if [ -f "$GH_FAKE_STATE.fail_api_user" ]; then
    printf 'fake gh: api user fails\n' >&2
    exit 1
  fi
  if [ "$3" = "--jq" ] && [ "$4" = ".login" ]; then
    printf '%s\n' "$login"
  else
    printf '{"login":"%s"}\n' "$login"
  fi
  exit 0
fi

if [ "$1" = "repo" ] && [ "$2" = "view" ]; then
  repo_target="$3"
  if [ -n "$FAKE_GH_REPOS" ] && [ -d "$FAKE_GH_REPOS/$repo_target" ]; then
    printf '{"name":"%s"}\n' "$repo_target"
    exit 0
  else
    printf 'repo %s not found\n' "$repo_target" >&2
    exit 1
  fi
fi

if [ "$1" = "repo" ] && [ "$2" = "create" ]; then
  repo_target="$3"
  if [ -n "$FAKE_GH_REPOS" ]; then
    mkdir -p "$FAKE_GH_REPOS/$repo_target"
    git init --bare -q "$FAKE_GH_REPOS/$repo_target"
  fi
  printf 'https://github.com/%s\n' "$repo_target"
  exit 0
fi

if [ "$1" = "api" ] && [ "$2" = "graphql" ]; then
  if [ -f "$GH_FAKE_STATE.fail_graphql" ]; then
    printf 'fake gh: api graphql fails\n' >&2
    exit 1
  fi
  comment_id=""
  new_body=""
  for arg in "$@"; do
    case "$arg" in
      id=*) comment_id="${arg#id=}" ;;
      body=*) new_body="${arg#body=}" ;;
    esac
  done
  reject_pipe "$new_body"
  json_escape "$new_body"
  B="$escaped" awk -F'|' -v OFS='|' -v i="$comment_id" \
    '$2 == i { $3 = ENVIRON["B"] } { print }' "$GH_FAKE_STATE.comments" > "$GH_FAKE_STATE.comments.tmp"
  mv "$GH_FAKE_STATE.comments.tmp" "$GH_FAKE_STATE.comments"
  exit 0
fi

sub="$1 $2"
shift 2

# Parse the common flag set. Positional handling differs per subcommand.
head=""
base=""
url=""
state=""
json_fields=""
title=""
body=""
required=0
match_sha=""
strategy=""
subject=""
comment_body=""
draft=0
undo=0
while [ $# -gt 0 ]; do
  case "$1" in
    --head) head="$2"; shift 2 ;;
    --base) base="$2"; shift 2 ;;
    --state) state="$2"; shift 2 ;;
    --json) json_fields="$2"; shift 2 ;;
    --title) title="$2"; shift 2 ;;
    --body) body="$2"; shift 2 ;;
    --required) required=1; shift ;;
    --match-head-commit) match_sha="$2"; shift 2 ;;
    --subject) subject="$2"; shift 2 ;;
    --url) url="$2"; shift 2 ;;
    --draft) draft=1; shift ;;
    --undo) undo=1; shift ;;
    --merge|--squash|--rebase) strategy="$1"; shift ;;
    *)
      if [ -z "$url" ]; then url="$1"; fi
      shift ;;
  esac
done

# A PR record is `cwd|head|url|base|state|queue|created_oid|title|body|is_draft`.
# Fields 8, 9, 10 hold title, body, and the is_draft flag (1 or empty). It is
# keyed by (cwd, head); commands that carry only a URL (`pr merge`, `pr checks`,
# `pr view`) look the record up by URL instead.
cwd_now=$PWD
if [ -n "$head" ]; then
  first_line_with "$cwd_now|$head|" "$GH_FAKE_STATE"
else
  first_line_with "|$url|" "$GH_FAKE_STATE"
fi
IFS='|' read -r rec_cwd rec_head pr_url pr_base pr_state pr_queue created_oid pr_title pr_body is_draft_field pinned_head rec_rest <<EOF
$record
EOF

# A URL-only command derives the head from the record it just looked up.
lookup_head="$head"
if [ -z "$lookup_head" ] && [ -n "$pr_url" ]; then
  lookup_head=$rec_head
fi

# The head OID, resolved live so head movement is visible to the fake. A
# record may pin the head the PR was merged or opened at (field 11), so a
# branch that moved on since is visible: the PR's head is behind the tip.
# Only the commands that report or record the head call this, so the others
# run no git.
resolve_head_oid() {
  head_oid=""
  if [ -n "$lookup_head" ]; then
    head_oid=$(git rev-parse --verify -q "refs/heads/$lookup_head" 2>/dev/null)
  fi
  if [ -n "$pinned_head" ]; then
    head_oid="$pinned_head"
  fi
}

# The origin the insteadOf rewrite points at — where a fake merge really
# lands. Read only by the commands that need it.
resolve_origin() {
  origin=$(git config --get remote.origin.url 2>/dev/null)
}

pr_number=${pr_url##*/}

emit_pr() {
  # Determine isDraft from the state file field or the current draft flag.
  draft_json="false"
  if [ "$is_draft_field" = "1" ] || [ "$draft" = "1" ]; then
    draft_json="true"
  fi
  # url,number,state,mergeCommit,headRefOid,isDraft — mergeCommit is an
  # object or null.
  if [ "$pr_state" = "MERGED" ]; then
    resolve_origin
    merge_oid=$(git -C "$origin" rev-parse "refs/heads/$pr_base" 2>/dev/null || printf '')
    printf '{"url":"%s","number":%s,"state":"%s","mergeCommit":{"oid":"%s"},"headRefOid":"%s","isDraft":%s,"title":"%s","body":"%s"}' \
      "$pr_url" "$pr_number" "$pr_state" "$merge_oid" "$head_oid" "$draft_json" "$pr_title" "$pr_body"
  else
    printf '{"url":"%s","number":%s,"state":"%s","mergeCommit":null,"headRefOid":"%s","isDraft":%s,"title":"%s","body":"%s"}' \
      "$pr_url" "$pr_number" "$pr_state" "$head_oid" "$draft_json" "$pr_title" "$pr_body"
  fi
}

case "$sub" in
  "pr list")
    if [ -f "$GH_FAKE_STATE.fail_list" ]; then
      printf 'fake gh: pr list fails\n' >&2
      exit 1
    fi
    # Let apply's fingerprint observation see the PR, then model it
    # disappearing before execution performs its second observation.
    if [ "${GH_FAKE_LIST_EMPTY_AFTER_FIRST:-0}" = "1" ] &&
       [ "$(grep -c '^pr list ' "$GH_FAKE_LOG")" -gt 1 ]; then
      grep -vF "$cwd_now|$head|" "$GH_FAKE_STATE" > "$GH_FAKE_STATE.tmp" || true
      mv "$GH_FAKE_STATE.tmp" "$GH_FAKE_STATE"
      printf '[]\n'
    elif [ -z "$pr_url" ]; then
      printf '[]\n'
    elif [ "$state" = "open" ] && [ "$pr_state" != "OPEN" ] && [ "$pr_state" != "QUEUED" ]; then
      # Like the real `gh`, `--state open` hides a merged or closed PR.
      printf '[]\n'
    else
      resolve_head_oid
      printf '['
      emit_pr
      printf ']\n'
    fi
    ;;
  "pr view")
    if [ -z "$pr_url" ]; then
      printf 'no pull requests found for branch "%s"\n' "$head" >&2
      exit 1
    fi
    # A queued merge is observed as merged on the poll that follows the merge
    # request — the model of a merge queue processing between polls.
    if [ "$pr_state" = "QUEUED" ]; then
      pr_state="MERGED"
      awk -F'|' -v OFS='|' -v u="$pr_url" -v n="$pr_state" \
        '$3 == u { $5 = n } { print }' "$GH_FAKE_STATE" > "$GH_FAKE_STATE.tmp"
      mv "$GH_FAKE_STATE.tmp" "$GH_FAKE_STATE"
    fi
    if [ -f "$GH_FAKE_STATE.fail_view.$json_fields" ]; then
      printf 'fake gh: pr view --json %s fails\n' "$json_fields" >&2
      exit 1
    fi
    if [ -f "$GH_FAKE_STATE.malformed_view.$json_fields" ]; then
      printf '{not json\n'
      exit 0
    fi
    if [ "$json_fields" = "comments" ]; then
      entries=$(awk -F'|' -v u="$pr_url" '$1 == u {printf "{\"id\":\"%s\",\"body\":\"%s\",\"author\":{\"login\":\"%s\"}},", $2, $3, $4}' "$GH_FAKE_STATE.comments" 2>/dev/null)
      printf '{"comments":[%s]}\n' "${entries%,}"
      exit 0
    fi
    resolve_head_oid
    emit_pr
    printf '\n'
    ;;
  "pr create")
    if [ -n "$pr_url" ]; then
      printf 'a pull request for branch "%s" into branch "%s" already exists:\n%s\n' \
        "$head" "$base" "$pr_url" >&2
      exit 1
    fi
    number=1
    while IFS= read -r line || [ -n "$line" ]; do number=$((number + 1)); done < "$GH_FAKE_STATE"
    pr_url="https://github.com/acme/pull/$number"
    # Field 7 records the head oid at creation — `--match-head-commit`
    # compares against this, so a head that moves after the PR is opened is
    # refused, exactly like the real `gh`. Fields 8, 9 hold the JSON-escaped
    # title and body, and field 10 holds the initial draft state
    # (1 when --draft is passed, empty otherwise).
    reject_pipe "$title"
    reject_pipe "$body"
    draft_field=""
    [ "$draft" = "1" ] && draft_field="1"
    resolve_head_oid
    json_escape "$title"
    escaped_title=$escaped
    json_escape "$body"
    printf '%s|%s|%s|%s|%s|%s|%s|%s|%s|%s\n' "$cwd_now" "$head" "$pr_url" "$base" "OPEN" "" "$head_oid" "$escaped_title" "$escaped" "$draft_field" >> "$GH_FAKE_STATE"
    printf '%s\n' "$pr_url"
    ;;
  "pr edit")
    # gh pr edit --url <url> [--title <title>] [--body <body>]
    # The main loop already captured --url, --title, --body into $url, $title, $body.
    if [ -z "$url" ]; then
      printf 'missing --url flag\n' >&2
      exit 1
    fi
    # Look up the PR by URL in the fake state.
    if [ -z "$record" ]; then
      printf 'no pull request found for URL "%s"\n' "$url" >&2
      exit 1
    fi
    old_head=$rec_head
    reject_pipe "$title"
    reject_pipe "$body"
    json_escape "$title"
    final_title=$escaped
    json_escape "$body"
    final_body=$escaped
    if [ -z "$final_title" ]; then
      final_title=$pr_title
    fi
    if [ -z "$final_body" ]; then
      final_body=$pr_body
    fi
    # Rebuild the record: cwd|head|url|base|state|queue|created_oid|title|body|is_draft
    new_record="${cwd_now}|${old_head}|${pr_url}|${pr_base}|${pr_state}|${pr_queue}|${created_oid}|${final_title}|${final_body}|${is_draft_field}"
    # Replace the old record in the state file.
    # Every other record, trailing blank lines dropped as `$(grep -v)` did.
    text=
    while IFS= read -r line || [ -n "$line" ]; do
      case $line in
        *"|${old_head}|"*) ;;
        *) text="$text$line$nl" ;;
      esac
    done < "$GH_FAKE_STATE"
    while :; do
      case $text in
        *"$nl") text=${text%"$nl"} ;;
        *) break ;;
      esac
    done
    printf '%s\n' "$text" > "$GH_FAKE_STATE"
    printf '%s\n' "$new_record" >> "$GH_FAKE_STATE"
    ;;
  "pr checks")
    if [ -z "$pr_url" ]; then printf '[]\n'; exit 0; fi
    entries=$(grep -F "$pr_url|" "$GH_FAKE_CHECKS" | awk -F'|' '{printf "{\"name\":\"%s\",\"bucket\":\"%s\",\"state\":\"%s\",\"link\":\"%s\"},", $2, $3, $4, $5}')
    entries=${entries%,}
    printf '[%s]\n' "$entries"
    # The real `gh pr checks` exits 8 while anything is pending.
    if grep -F "$pr_url|" "$GH_FAKE_CHECKS" | awk -F'|' '$3 == "pending" { found=1 } END { exit !found }'; then
      exit 8
    fi
    ;;
    "pr ready")
    # gh pr ready --undo <url> — convert a ready PR to draft.
    if [ "$undo" = "1" ] && [ -n "$url" ]; then

      # Fail fast if GH_FAKE_READY_FAIL is set — used by tests that
      # exercise independent conversion failure.
      if [ "${GH_FAKE_READY_FAIL:-0}" = "1" ]; then
        printf 'could not convert pull request to draft: testing failure\n' >&2
        exit 1
      fi
      # Fail if the PR is not found in state.
      if [ -z "$record" ]; then
        printf 'could not convert pull request to draft: not found\n' >&2
        exit 1
      fi
      # Update the is_draft field (column 10) to "1" (draft).
      awk -F'|' -v OFS='|' -v u="$url" \
        '$3 == u { $10 = "1" } { print }' "$GH_FAKE_STATE" > "$GH_FAKE_STATE.tmp"
      mv "$GH_FAKE_STATE.tmp" "$GH_FAKE_STATE"
    fi
    ;;
  "pr merge")
    if [ -z "$pr_url" ]; then
      printf 'no pull request found\n' >&2
      exit 1
    fi
    resolve_origin
    if [ -n "$match_sha" ] && [ "$match_sha" != "$created_oid" ]; then
      printf 'commit %s does not match head of branch "%s" (created at %s)\n' "$match_sha" "$lookup_head" "$created_oid" >&2
      exit 1
    fi
    # A real merge lands in the origin, so the merged result SHA genuinely
    # exists in the base branch's history. Identity is forced because the
    # origin repo has none configured.
    git -C "$origin" checkout -q "$pr_base" 2>/dev/null || git -C "$origin" checkout -q -b "$pr_base" main
    case "$strategy" in
      --squash)
        git -C "$origin" merge -q --squash "$lookup_head"
        git -C "$origin" -c user.name="ivar fake" -c user.email="fake@ivar.invalid" commit -q -m "${subject:-fake squash merge of $lookup_head}"
        ;;
      --rebase)
        git -C "$origin" -c user.name="ivar fake" -c user.email="fake@ivar.invalid" rebase -q "$pr_base" "$lookup_head"
        git -C "$origin" checkout -q "$pr_base"
        git -C "$origin" merge -q --ff-only "$lookup_head"
        ;;
      *)
        git -C "$origin" -c user.name="ivar fake" -c user.email="fake@ivar.invalid" merge -q --no-ff "$lookup_head" -m "${subject:-fake merge of $lookup_head}"
        ;;
    esac
    # Queued-then-merged: a merge request through a queue lands QUEUED, and
    # the next `pr view` observes MERGED.
    new_state="QUEUED"
    awk -F'|' -v OFS='|' -v u="$pr_url" -v n="$new_state" \
      '$3 == u { $5 = n } { print }' "$GH_FAKE_STATE" > "$GH_FAKE_STATE.tmp"
    mv "$GH_FAKE_STATE.tmp" "$GH_FAKE_STATE"
    ;;
  "pr comment")
    reject_pipe "$body"
    comment_id=$(next_comment_id)
    json_escape "$body"
    printf '%s|%s|%s|%s\n' "$url" "$comment_id" "$escaped" "$login" >> "$GH_FAKE_STATE.comments"
    ;;
  *)
    printf 'unknown command: %s\n' "$sub" >&2
    exit 1
    ;;
esac
exit 0
