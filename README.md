# cloak: secrets manager CLI

**Secret Management at Scale.** `cloak` is the command line tool for [Cloak](https://cloakapp.dev), a secrets manager for API keys, database URLs and other environment variables. An alternative to `.env` files: it starts your programs with the secrets they need, so your team can stop passing files around.

- Runs any program with its secrets as environment variables: Node.js, Python, Go, Rust, Docker, anything
- Separate values for development, staging and production
- Your own development values, without changing anyone else's
- Read access: people can use a secret without seeing its value in Cloak
- History of every value, with restore
- AI agents: choose which secrets each coding agent can use, and for how long
- macOS, Linux and Windows

## Install

macOS and Linux:

```bash
curl -fsSL https://cloakapp.dev/install.sh | sh
```

Windows, in PowerShell:

```powershell
irm https://cloakapp.dev/install.ps1 | iex
```

Homebrew:

```bash
brew install downstream-key/tap/cloak
```

npm:

```bash
npm install -g @cloakapp/cli
```

## Quick start

Create a free account at [cloakapp.dev](https://cloakapp.dev), then:

```bash
cloak login                 # approve this computer in your browser
cloak setup                 # choose a workspace and environment for this folder
cloak import .env -e dev    # upload the secrets you already have, for your team
cloak run -- npm start      # start your app with them
```

## Commands

| Command | What it does |
| --- | --- |
| `cloak login` | Sign in this computer |
| `cloak logout` | Sign it out |
| `cloak setup` | Link this folder to a workspace and environment |
| `cloak run -- <command>` | Start a program with its secrets |
| `cloak secrets` | List secret names, without values |
| `cloak get <NAME>` | Print one value |
| `cloak set <NAME>` | Add or change a value, typed in or piped |
| `cloak import <file>` | Import a `.env` file |

Add `-w <workspace> -e <environment>` to use another environment than the folder's. `dev`, `stg` and `prod` are short for `development`, `staging` and `production`.

## Your own development values

Everyone starts with the team's development secrets and can use a different value for any of them. In development, `cloak set` and `cloak import` change only yours:

```bash
cloak set DATABASE_URL           # only for you
cloak set DATABASE_URL -e dev    # for everyone
```

`cloak run` uses your value where you have one, and the team's for the rest. `cloak secrets --mine` lists what you set yourself. Staging and production have one value for everyone.

## AI agents

An AI gets access of its own, not your login. Add `https://cloakapp.dev/mcp` to it as an MCP server, for example in Claude Code:

```bash
claude mcp add --transport http cloak https://cloakapp.dev/mcp
```

When it signs in, Cloak opens in your browser. You choose the environments and secrets it can use, and when that ends. Anything you don't choose doesn't exist for it, not even the name.

The AI then starts programs with `cloak run --pass <pass> -- <command>`. Each pass works once, and values are hidden in what the program prints. Values shorter than 6 characters are hidden as words of their own: `3000` in `port 3000`, but not in `13000`. To read a value itself, it has to ask you every time.

If an AI agent starts `cloak` without a pass, it refuses to use your login. It notices this from what the agent sets for its commands and from the programs above it. An AI that deliberately hides this could still use your login, because it runs as you. A program can also give away the secrets it was started with. So only give an AI secrets you are willing to risk.

## Scripts

With `-w` and `-e`, nothing is asked:

```bash
cloak run -w "My workspace" -e staging -- npm test
cloak set APP_URL=https://staging.example.com -w "My workspace" -e staging
```

## Questions

### How do I replace my .env file?

Run `cloak import .env -e dev`, put `cloak run --` in front of your start command, and delete the file. Without `-e dev` the values are only for you.

### Does cloak write secrets to disk?

`cloak run` doesn't. It passes them to the program as environment variables.

### Can I commit cloak.toml?

Yes. It holds a workspace id and an environment name, and nothing secret.

### Where is my login kept?

In the macOS Keychain, Windows Credential Manager or the Secret Service on Linux.

### How are secrets encrypted?

Values are encrypted before they are stored. Each project has its own key, which is locked by a master key kept outside the database. Secret names are not encrypted.

### Is Cloak open source?

This command line tool is, under Apache 2.0. The Cloak service is not.

## Development

```bash
cargo test
CLOAK_URL=http://localhost:3000 cargo run -- login
```

[Report a vulnerability](https://github.com/Downstream-Key/cloak-cli/security/advisories/new), [Apache 2.0](LICENSE)
