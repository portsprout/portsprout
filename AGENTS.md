# Repository policy

This policy applies to every contributor, human or automated, and to code,
documentation, commit messages, issues, pull requests, images and workflow logs.

The repository documents the engineering knowledge produced by the project. It
does not document the circumstances of the people developing it.

## Before every commit

- Does this serve an external developer?
- Is it necessary for reproducibility?
- Is it supported by evidence?
- Is it appropriate for a public engineering repository?
- Could it unnecessarily reveal personal information?
- Can it be said more precisely with fewer words?

Revise or remove content that fails a check.

## Privacy

Never publish:

- Network addresses, hostnames, SSIDs, MAC addresses or topology in actual use.
- Device names, serial numbers, hardware inventory or availability.
- User names, personal paths, domains, e-mail addresses, locations or schedules.
- Employers, customers, unrelated projects, correspondence or conversations.
- Credentials, tokens, private keys, login links, flash dumps, packet captures
  or unredacted logs.
- Personally identifiable image metadata.

Use documentation addresses (192.0.2.0/24, 198.51.100.0/24, 203.0.113.0/24),
`example.com` names and explicit placeholders. Keep machine-specific
configuration outside version control. Commit with a GitHub noreply address.
Preserve authorship, copyright notices, licenses and third-party attribution.

Report a privacy finding by category and location. Never repeat the value. Treat
a published credential as compromised: revoke it first, then clean up.

## Documentation

- Concise, neutral, technically precise English. Sentence-case headings.
- State facts, decisions, constraints, results or instructions. No diaries,
  debugging stories, plans that have been superseded, marketing or emojis.
- No references to conversations with, or sessions of, coding assistants.
- Working notes, raw results and lab journals stay outside this repository.
- Describe the state of the project. The Git history describes its changes.
- Do not claim performance, compatibility, security or production readiness
  without evidence. Portsprout includes proprietary Espressif radio libraries and
  is not fully open source as a binary.

## Measurements

Structure an experiment as objective, method, configuration, results, analysis,
limitations and conclusion. Omit a heading that would be empty.

- State sample sizes, versions, payload sizes and signal strength.
- Mark each statement as measured, calculated, external or hypothetical when that
  is not obvious.
- Keep failed runs and negative results when omitting them would misrepresent the
  evidence. Never select, adjust or merge results of different workloads.
- Leave out circumstances that do not affect reproducibility.

## Commits

Use [Conventional Commits](https://www.conventionalcommits.org/) with a subject
of at most 72 characters:

    fix(network): prevent receive queue overflow

The body explains the technical rationale when the subject does not. Keep commits
focused and reviewable. Leave out private details, session narratives, raw
output and internal task numbers.

Do not force-push, rewrite published history, or delete branches, tags or
releases without the maintainer's explicit approval. Take a private backup
first and do the rewrite in an isolated clone.

## Code

- Keep firmware in `firmware/`, reusable crates in `crates/`, host tools in
  `tools/`, web pages in `web/` and documentation in `docs/`.
- Pin toolchains, dependencies and workflow actions. Prefer few dependencies.
- Comments explain a constraint the code cannot show.
- Do not weaken a security or privacy check to make a change pass.
- Run the checks in [CONTRIBUTING.md](CONTRIBUTING.md) before publishing.
