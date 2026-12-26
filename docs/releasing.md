# Releasing Spores

## The Site

```bash
hypha mycelium root yourdomain.com --name "Your Name" --synopsis "What you publish"
```

This makes a key pair, a catalog of your spores (the mycelium), and a signed `cmn.json` that
names both. Everything is in `~/.cmn/mycelium/yourdomain.com/`:

| Path | Content |
| :--- | :--- |
| `keys/private.pem` | Your signing key. Back it up: without it, nobody can publish for the domain. |
| `public/` | What the web server serves, at the root of the domain. |

The endpoints in `cmn.json` are below `https://yourdomain.com`. If the files are elsewhere,
such as on a CDN, pass `--endpoints-base-url URL`. `cmn.json` itself is always fetched from
`https://yourdomain.com/.well-known/cmn.json`.

Run the command again to change the description. The endpoints stay unless you pass
`--endpoints-base-url`.

With `--site-path PATH`, a site can be in any directory, for example in a repository.

## The Description

`spore.core.json` in the root of the project describes the spore. `hypha hatch` creates and
changes it:

```bash
hypha hatch --id signing-lib --name "Signing Library" \
  --synopsis "Ed25519 signatures" --license MIT \
  --domain yourdomain.com --intent "Sign documents without a server"
```

| Member | |
| :--- | :--- |
| `name`, `synopsis` | Required. |
| `domain` | The domain that publishes it. |
| `id` | Stays the same across releases, and says which listed spore a release replaces. |
| `intent` | What it is for. Repeat `--intent` for more entries. |
| `mutations` | What changed from the spore before it. Repeat `--mutations`. |
| `version` | A label for people. Nothing compares it. |
| `license` | An SPDX identifier. |
| `tree.entry`, `tree.media_type` | The file to open first, and the type of the content, for content that is not source code. |
| `bonds` | Relations to other spores. |

The key, the content hash, the size, the time, and the bond to the previous release are filled
in when you release.

### Bonds

```bash
hypha hatch bond set --uri "$URI" --relation depends_on --id signing-lib \
  --reason "Verifies signatures"
hypha hatch bond remove --uri "$URI"
```

Parameters of a bond are given as pairs: `--with KEY` followed by `--text TEXT` or
`--json JSON`.

`hatch bond sync` makes the bonds of one relation equal to a list, which suits scripts:

```bash
hypha hatch bond sync --relation follows --domain yourdomain.com --spec bonds.json
hypha hatch bond sync --relation follows --domain yourdomain.com --spec bonds.json --check
```

`bonds.json` is an array in the order the bonds should have. Of each entry, only `id` is
required:

```json
[
  { "id": "strain-service", "reason": "Runs as a service" },
  { "id": "strain-account", "domain": "other.example", "with": { "level": 2 } },
  { "id": "local-lib", "source": "../local-lib" }
]
```

An entry without `uri` gets the URI of the spore that its domain's site lists under the id. If
there is none, it gets the URI that releasing its `source` now would give; without `source`,
that is the directory next to this one that is named like the id. For a site that is not in its
usual place, pass `--site DOMAIN --path PATH`.

With `--check` nothing is written, and the exit code is 7 if something differs.

## Release

```bash
hypha release --domain yourdomain.com --dry-run     # show the URI
hypha release --domain yourdomain.com
```

A release hashes the files, signs the description, writes it with the content to the site, and
lists it. Set `defaults.domain` to leave out `--domain`.

Files that `.gitignore` excludes are not published, and neither are `.git` and `.cmn`. Links
and special files are errors.

Releasing the same content with the same description again changes nothing and returns the
existing URI. After a change, the new spore names the previous one with the same `id` as its
origin (`spawned_from`), and replaces it in the list. The first release of a working copy made
by `hypha spawn` names the spore it was made from. `--parent URI` chooses another origin.
Nothing is written to the project.

### Delivery

| Option | |
| :--- | :--- |
| `--dist archive` | One compressed file. The default, and good for source code. |
| `--dist tree` | One file per distinct content. Visitors fetch only what they lack or choose, and unchanged files are not uploaded again. Good for large files. |
| `--expanded` | Also publish the files under their own names, for web servers and people. |
| `--access restricted` | Say that the content needs a credential. Your web server has to ask for it. |
| `--replicable no` | Do not permit others to host it. |
| `--git-url URL`, `--git-ref REF` | Where the source repository is, for people. Hypha never clones it. |

Repeat `--dist` to offer both ways, the better one first. What you leave out stays as in the
previous release, except for the git ref when the content changed. Changing only the delivery
keeps the URI.

## Upload

Copy `public/` to the web server. Upload `.well-known/cmn.json` last, because it names the
other files. All files except `cmn.json` have names that follow from their content, so they can
be cached forever.

To try a site before uploading it, run `hypha mycelium serve yourdomain.com`.

Then tell a Synapse, if you want to be found:

```bash
hypha mycelium pulse --synapse synapse.cmn.dev \
  --file ~/.cmn/mycelium/yourdomain.com/public/.well-known/cmn.json
```

## Withdraw

```bash
hypha mycelium spore yank --id signing-lib            # take it off the list
hypha mycelium spore unyank --id signing-lib          # put it back
hypha mycelium spore yank --id signing-lib --purge    # delete its files too
```

A spore that is not listed can still be fetched by its URI. `--purge` breaks references to it,
and cannot take back copies. `--hash` instead of `--id` names a spore without an id, or one of
another author.

## Host Spores of Others

```bash
hypha replicate "$URI" --domain yourdomain.com
hypha replicate --refs --domain yourdomain.com        # all that spore.core.json bonds to
```

A replica has the same hash and the signature of its author; your domain signs only that it
hosts it. If the host of a spore does not permit replicas, the command fails.
