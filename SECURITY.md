# Security policy

## Supported versions

TruckBed is pre-alpha and has no releases yet. Only the latest commit on `main` gets security fixes.

## Reporting a vulnerability

Please don't open a public issue for a security problem.

Report it privately through GitHub: [Report a vulnerability](https://github.com/ForeverFreed/truckbed/security/advisories/new) (the repository's **Security** tab). The report is visible only to you and the maintainer.

A useful report says:

- what an attacker can do, and what they need first (an account, network access, a file in a library);
- the steps to reproduce it, on which commit;
- any logs or a proof of concept.

You'll get a reply within a week. TruckBed is maintained by one person in their spare time, so a fix can take longer than that; you'll be told what's planned. Once it's fixed, the advisory is published and credits you, unless you'd rather not be named.

## What counts

Anything that lets someone do what the server shouldn't allow, for example:

- getting past sign-in, or one account reading or changing another's data;
- a plugin escaping its sandbox or exceeding the permissions it was granted;
- a media file, subtitle or metadata file that makes the server run code, read files outside its libraries, or stop working;
- secrets (passwords, tokens, API keys) showing up in logs, responses or files that others can read.

A problem in a dependency counts too if it can be reached through TruckBed.

Not a security problem: a bug that needs an administrator's account to trigger and only does what an administrator can already do.
