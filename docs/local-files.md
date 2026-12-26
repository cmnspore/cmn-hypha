# Local Files and Policy

The CMN protocol does not say how a client stores things or what it lets a user do. This is
what Hypha does.

## Environment

| Variable | |
| :--- | :--- |
| `CMN_HOME` | Base directory instead of `~/.cmn` |
| `CMN_SANDBOX` | `1` allows content without a verdict, see [Review](./evolution.md#review) |
| `SYNAPSE_TOKEN_SECRET` | Token for the Synapse in use |

## `CMN_HOME`

| Path | Content |
| :--- | :--- |
| `mycelium/DOMAIN/` | A site: `keys/` and `public/` |
| `hypha/config.toml` | Configuration; see `hypha config list` |
| `hypha/synapse/DOMAIN/` | A Synapse node, with its token |
| `hypha/credential/` | Tokens for restricted content, one file per domain |
| `hypha/state/` | Trust: what Hypha learned about domains, and your verdicts |
| `hypha/cache/` | Fetched documents and files |

The cache can be deleted at any time: `hypha cache clean --all`, or
`hypha cache clean --older-than-days 30`. Neither touches the trust state.

## Trust State

For each domain, Hypha remembers the last `cmn.json` it accepted and the keys that the domain
confirmed. Later it refuses

- an older state, or a different one with the same serial;
- a new key that the previous key did not sign for;
- a serial that jumps far ahead.

If a domain really lost its key, ask its owner over another channel, and then run
`hypha trust forget DOMAIN`. The next state is accepted like that of a new domain.

A file here that cannot be read is an error, `state_damaged`. Hypha does not continue as if it
had never seen the domain. Restore the file from a backup.

A key that a domain confirmed is trusted for `cache.key_trust_ttl_s` without asking again. If
the domain cannot be reached, the default Synapse can vouch for the key, but not for a domain
that you never reached before unless `cache.require_domain_first_key` is `false`. The result
then has the trust `second_class`, and nothing of it is remembered. To never ask a Synapse, set
`cache.key_trust_synapse_witness_mode` to `require_domain`.

## Working Directory

| Path | Content |
| :--- | :--- |
| `spore.core.json` | The description of the spore; part of the content |
| `.cmn/upstream/` | The signed spore this copy was made from, and the list of its files |
| `.cmn/bonds/` | Fetched bonds |
| `.cmn/absorb/` | Spores laid out for merging, and `ABSORB.md` |

`.cmn/.gitignore` keeps all but `upstream/` out of git. `.cmn` is never published.

## Received Content

Content is hashed completely before any file reaches a project. A file that the signed hash does
not cover fails the check, whatever its name.

Hypha also refuses content with a path component `.git` or `.cmn`, in any case and with the
disguises that file systems accept, because tools act on these directories without being asked.
The list is `cache.spore_reject_path_components`. This is no sandbox: build scripts, editor
settings, and package manager settings can also run by themselves.

`cache.spore_max_content_bytes` and `cache.spore_max_files` limit what is fetched.

## Network

Only `https://` addresses are used, and `http://` for `.onion` and `.i2p` hosts, whose networks
encrypt themselves. Those need a proxy, and are never looked up in the public DNS:

```bash
hypha config set network.onion_proxy_url socks5h://127.0.0.1:9050
hypha config set network.i2p_proxy_url http://127.0.0.1:4444
```

`network.proxy_url` is for all other hosts. Addresses in private networks are refused.

## Tokens

Tokens are never given on the command line, where other programs can see them. Name the place
instead:

```bash
hypha credential set shop.example --token-secret-prompt
hypha synapse config synapse.example --token-secret-file token.txt
hypha search text --synapse-token-secret-env MY_TOKEN
```

The credential of a domain is sent to the hosts that the domain's `cmn.json` names, and dropped
if one of them redirects elsewhere. For a Synapse, a token from the command line comes first,
then `SYNAPSE_TOKEN_SECRET`, then the stored one. A stored token is only sent to the address it
was stored for.
