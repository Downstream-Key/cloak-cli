#!/usr/bin/env node

// Takes the place of dist's own launcher when publishing to npm: see publish-npm.yml.
// npm may not run install scripts, so the first `cloak` downloads the program. When that
// connection closes early, dist's code never finishes and Node would quit without a word,
// as if the command had worked. Reaching `beforeExit` means just that, as `run` ends the
// process itself once the program has run.
const { run } = require("./binary");

let tries = 1;
process.on("beforeExit", () => {
	if (tries++ < 3) return run("cloak");
	console.error("Could not download cloak. Check your network and try again.");
	process.exit(1);
});
run("cloak");
