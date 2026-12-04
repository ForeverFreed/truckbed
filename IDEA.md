# IDEA: the original brief

> This is the project's founding brief, kept as it was written.
> [`docs/architecture.md`](docs/architecture.md) turns it into requirements and an architecture,
> [`docs/roadmap.md`](docs/roadmap.md) tracks what's built, and
> [`docs/decisions.md`](docs/decisions.md) records every place the project has since moved on
> from it, e.g. the v1 theme is dark with a warm amber accent rather than deep purple (see
> [`DESIGN.md`](DESIGN.md)), and clients that can't share the web UI (tvOS, Roku) get their
> own repositories.

TruckBed is an open source movie and TV show library sharing application built in Rust, similar to Jellyfin, which is built from the ground up for the modern age. It uses modern protocols for transcoding on whatever GPU the server owner selects, and even supports quick adaptive bitrate switching during playback based on stream performance, similar to YouTube. This adaptive bitrate switcher feature won't re-encode entire media library files on disk, but instead transcode them dynamically using the GPU in realtime. It uses open libraries to grab metadata for content, and has subtitle and audio track management capabilities for media. It has a versatile server dashboard backend, which allows the server owner to change every setting in one unified interface, minimizing the need for external plugins. Another requirement is that it includes a strong plugin API for users to make their own plugins to modify server behavior without having to reinstall a whole new version. It should include support for email signup, at the server owner's discretion, and features like "forgot your password" and MFA, again, if the server owner chooses to enable them. It should include multiple themes, but default to a dark mode theme with a deep purple accent color. Finally, it should be built in such a way that native smart TV, mobile, desktop, and web apps can be built off of the same source code as much as possible, creating one master repository that doesn't require multiple repos to stay in sync for things to work correctly.
