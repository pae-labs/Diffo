# Notes for agents working in this repository

## Development

- Use semantic commit messages for commit message and pr title.
- Use feature branch and squash merge feature PRs.
- Bump version (dependes on the current standing, major, minor, or patch) only with functional code changes.

## Trophies

A trophy is a confirmed error that Diffo found in another project. Every project with at least one gets its own document at `docs/trophies/<project>.md`, for example [`docs/trophies/julia-in-lean.md`](docs/trophies/julia-in-lean.md). When you confirm a new error, add it to that project's document, or create the document if there is none.

- Count an error only after reproducing it without Diffo, with the unmodified original and the unmodified model.
- For each error, give the function, an example input with both answers, which side is wrong, why, and which inputs are affected.
- Name the exact commits of both sides and how to reproduce the error.
- Describe the fuzzing setup: which functions and argument types or call sequences were combined, how inputs were chosen, the seeds and the options.
- Show the driver: the code that calls each side, and one request with both answers.
- Say how long it ran, on how many processes and inputs, and how soon the error appeared.
- List differences that are not errors separately, with the reason.
- Say whether the error has been reported to the project. Do not report anything without the user's approval.
- Keep the status of every report in [`docs/trophies/README.md`](docs/trophies/README.md) and in the project's document. Use the status names listed there.
- Count errors and reports by the rules in [`docs/trophies/README.md`](docs/trophies/README.md#how-we-count), and update the counts there whenever a status changes.
- Keep everything that tracks trophies in `docs/trophies`: the list, the project documents, the drafts of reports and the [plan for fixes](docs/trophies/upstream-fixes.md).
