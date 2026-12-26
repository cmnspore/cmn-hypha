# Quick Start

## Install

```bash
brew install cmnspore/tap/hypha      # macOS, Linux
scoop bucket add cmnspore https://github.com/cmnspore/scoop-bucket && scoop install hypha   # Windows
cargo install cmn-hypha --locked     # with a Rust toolchain
```

## Get a Spore

Look at what a domain publishes. Hypha checks every signature and hash before it prints
anything:

```bash
hypha sense cmn://cmn.dev
hypha sense cmn://cmn.dev --id cmn-spec
```

The second command shows the spore that the domain lists as `cmn-spec`, with its full URI in
`result.cmn_url`. Use that URI from here on:

```bash
hypha taste "$URI"                                  # fetch for review
# read the files in result.path, then:
hypha taste "$URI" --verdict safe --notes "What you found"
hypha spawn "$URI"                                  # make a working copy
```

`spawn` refuses content that you have not reviewed. The verdict belongs to the content, so
the same spore from another host needs no second review.

[Working with Spores](./evolution.md) continues from here.

## Publish a Spore

You need a domain whose web server can serve static files.

```bash
hypha mycelium root yourdomain.com --name "Your Name"

cd your-project
hypha hatch --id your-project --name "Your Project" --synopsis "What it is" \
  --domain yourdomain.com --license MIT --intent "What it is for"
hypha release --domain yourdomain.com
```

Upload `~/.cmn/mycelium/yourdomain.com/public/` to the root of the web server. Anyone can now
fetch the spore by the URI that `release` printed. [Releasing Spores](./releasing.md) has the
details.

## Share Reviews Without a Domain

A hub gives you a subdomain that follows from your key, so that you can sign reviews:

```bash
hypha mycelium root --hub cmnhub.com
```

The result names your domain, and `cmn_json_path`, the file to register with the hub:

```bash
hypha mycelium pulse --synapse cmnhub.com --file "$CMN_JSON_PATH"
```

From then on, `hypha taste URI --verdict VERDICT` signs a report and sends it to the hub.
`result.shared` says whether that worked; your own verdict counts either way.
