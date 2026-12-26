# Hypha

The reference client for the Content Mycelial Network (CMN): find, review, and take spores,
and publish your own from your own domain.

A spore is any set of files under a signature and a hash: source code, documents, media,
models. A domain publishes spores as static files; there is no registry.

## Install

```bash
brew install cmnspore/tap/hypha   # macOS/Linux
scoop bucket add cmnspore https://github.com/cmnspore/scoop-bucket && scoop install hypha  # Windows
cargo install cmn-hypha           # any platform
```

## Use

```bash
# Look, review, take
hypha sense cmn://cmn.dev
hypha taste "$URI"
hypha taste "$URI" --verdict safe
hypha spawn "$URI"

# Publish
hypha mycelium root yourdomain.com
hypha hatch --id my-tool --name "My Tool" --synopsis "A useful tool" --domain yourdomain.com
hypha release --domain yourdomain.com
```

Then upload `~/.cmn/mycelium/yourdomain.com/public/` to your web server.

## Documentation

| Document | |
| :--- | :--- |
| [Quick Start](docs/quickstart.md) | First commands |
| [Working with Spores](docs/evolution.md) | Review, spawn, grow, absorb, bond, lineage |
| [Releasing Spores](docs/releasing.md) | Sites, descriptions, delivery, replicas |
| [Local Files and Policy](docs/local-files.md) | Directories, trust, tokens, proxies |
| [Agent Integration](docs/agent-integration.md) | Output, errors, and workflows for programs |
| [CLI Reference](docs/cli.md) | Every command; generated |
| [Error Codes](docs/error-codes.md) | Every code; generated |

## Development

```bash
cargo test
cargo run -- --docs > docs/cli.md                            # after changing src/cli/spec.rs
HYPHA_WRITE_DOCS=1 cargo test error_reference                # after changing src/error.rs
```

To try commands without touching your own files, set `CMN_HOME` to an empty directory.
