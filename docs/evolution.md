# Working with Spores

A working copy of a spore is your own project. You can change it, follow the author's later
releases, take changes from others, and publish it under your own domain.

| Command | |
| :--- | :--- |
| `hypha taste` | Fetch content for review, and record a verdict |
| `hypha spawn` | Make a working copy |
| `hypha grow` | Switch an unmodified copy to another spore, such as a newer release |
| `hypha absorb` | Lay out other spores for merging them into a modified copy |
| `hypha bond` | Fetch the spores that `spore.core.json` refers to |
| `hypha lineage` | Ask a Synapse what came from a spore, or where it came from |

## Review

```bash
hypha taste "$URI"
hypha taste "$URI" --verdict safe --notes "Read all of src/" --notes "No network access"
```

The first command puts the files in a directory of the cache, `result.path`, outside of any
project. The verdicts are `sweet`, `fresh`, `safe`, `rotten`, and `toxic`.

| Verdict | `spawn`, `grow`, `absorb`, `bond` |
| :--- | :--- |
| none | Refuse with `not_tasted`. `error.spores` lists all that need a review. |
| `sweet`, `fresh`, `safe` | Continue |
| `rotten` | Warn and continue |
| `toxic` | Refuse with `toxic` |

In an isolated environment that you throw away afterwards, `CMN_SANDBOX=1` allows content
without a verdict. `toxic` is still refused, and no verdict is recorded.

Large content can be fetched in part, if its host offers it file by file:

```bash
hypha taste "$URI" --path src/ --path "*.md"
hypha taste "$URI" --max-file-size-bytes 1000000
```

`result.complete` says whether everything is there, and `result.skipped_files` what is not.

`--synapse` shows the reports of others. They are claims to weigh, not a replacement for your
own review.

## Spawn

```bash
hypha spawn "$URI"                  # a directory named after the spore
hypha spawn "$URI" my-copy --git --bond
```

The files are exactly those of the author. `.cmn/upstream/` remembers the signed spore they
came from.

## Grow

```bash
hypha grow "$NEW_URI"
```

You choose the target. Hypha does not guess what is newer: a Synapse lists who claims to
descend from a spore, and anyone can claim that. To see what the author's domain lists now:

```bash
hypha sense cmn://author.example --id the-spore
```

If any file differs from the upstream, `grow` changes nothing and returns `local_modified` with
the paths. Use `absorb` then.

## Absorb

```bash
hypha absorb "$URI" "$OTHER_URI"
hypha absorb --discover --synapse synapse.cmn.dev     # descendants of the upstream
```

The spores are laid out in `.cmn/absorb/`, with `ABSORB.md` as instructions for the merge. Give
it to an agent, or follow it yourself: compare, agree on a plan, merge, and record the origin:

```bash
hypha hatch bond set --uri "$URI" --relation absorbed_from
hypha absorb --clean
```

## Bond

```bash
hypha bond              # fetch what is missing
hypha bond --status     # show without fetching
hypha bond --clean      # remove what is no longer declared
```

Each spore is in `.cmn/bonds/NAME/content/`, where the name is the id of the bond if it has
one. `.cmn/bonds/bonds.json` lists the names. `spawned_from` and `absorbed_from` are history and
are not fetched.

A build can use the content directly. Keep such paths out of what you publish:

```toml
# .cargo/config.toml
[patch.crates-io]
signing-lib = { path = ".cmn/bonds/signing-lib/content" }
```

## Lineage

```bash
hypha lineage "$URI" --synapse synapse.cmn.dev                    # descendants
hypha lineage "$URI" --synapse synapse.cmn.dev --direction out    # origins
hypha lineage "$URI" --synapse synapse.cmn.dev --relation depends_on
```

The answer lists the edges and describes the spores. It is what the index claims; `hypha sense`
verifies a spore.

## Publish Your Version

```bash
hypha mycelium root yourdomain.com
hypha hatch --domain yourdomain.com --intent "What your version is for"
hypha release --domain yourdomain.com
```

The first release names the upstream as its origin. Consider `hypha replicate --refs`, so that
your visitors can fetch everything from your domain.
