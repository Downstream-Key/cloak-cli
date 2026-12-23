# cloak

The command line tool for [Cloak](https://cloakapp.dev), the secrets manager for teams. It starts your programs with their secrets, without writing them to disk.

## Install

Mac and Linux:

```bash
curl -fsSL https://cloakapp.dev/install.sh | sh
```

Windows, in PowerShell:

```powershell
irm https://cloakapp.dev/install.ps1 | iex
```

With Homebrew or npm:

```bash
brew install downstream-key/tap/cloak
npm install -g @cloakapp/cli
```

Every download is on the [releases page](https://github.com/Downstream-Key/cloak-cli/releases). To check that one was built here, run `gh attestation verify <file> --repo Downstream-Key/cloak-cli`.

## Use

```bash
cloak login                         # sign in this computer
cloak setup                         # choose the workspace and environment for this folder
cloak run -- npm start              # start a program with its secrets
cloak run -e production -- ./app    # with another environment's

cloak secrets                       # list names, never values
cloak set API_KEY                   # asks for the value
cloak get API_KEY
cloak import .env

cloak logout
```

### In scripts and with AI agents

Nothing is asked when a command has all it needs. `-w` and `-e` replace the folder's `cloak.toml`:

```bash
cloak set RATE_LIMIT=20 -w "My workspace" -e staging
cloak run -w "My workspace" -e staging -- npm test
```

`NAME=VALUE` stays in the shell's history. For passwords and keys, use `cloak set NAME` and type the value or pipe it in.

## How it works

- `cloak login` opens a page where you check a code and approve the computer. You can sign it out again there, or with `cloak logout`.
- The login is kept in the system keychain (macOS Keychain, Windows Credential Manager or the Secret Service on Linux). Where there is none, set `CLOAK_TOKEN`. Programs started by `cloak run` do not get it.
- `cloak setup` writes a `cloak.toml` with the workspace's id and an environment. It contains nothing private, so it can be committed.
- `cloak run` replaces variables of the same name. If it cannot get every secret, it stops without starting the program.
- With Read access you can use secrets through `cloak run` without seeing them in Cloak. The program itself does get them, so only run programs you trust.

## Building it

Needs Rust 1.88 or newer.

```bash
cargo install --git https://github.com/Downstream-Key/cloak-cli
```

`CLOAK_URL` points it at another Cloak, such as `http://localhost:3000` during development. Only this computer can go without `https://`.

To release a version, change it in `Cargo.toml`, merge that, and push a tag with the same number, such as `v0.1.0`. GitHub builds the downloads and publishes them, to Homebrew and npm too. The settings are in `dist-workspace.toml`.

## Security

Please do not open a public issue for a vulnerability. Use [private reporting](https://github.com/Downstream-Key/cloak-cli/security/advisories/new) instead.

## License

[Apache 2.0](LICENSE)
