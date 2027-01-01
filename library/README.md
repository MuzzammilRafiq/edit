# Edit library

Start with the [film guide](guides/films.md) and the [engine guide](guides/engine.md). See the [workspace overview](../README.md) for setup and commands.

The local research notes in `docs/`, pinned checkouts in `references/`, and earlier collection in `legacy/` are excluded from Git. Links into those collections require the local copies.

## Inside the editor

[Follow a half-second cut through the source code](docs/editor-internals.md). See how Shotcut, FreeCut, Remotion and LosslessCut organize media, timing, rendering and export. Our [Rust track](../engine/src/sequence.rs) and [media test](../engine/tests/av.rs) implement the example without a Bloodshot runtime.

## Research and design

**Start with [How Bloodshot works](docs/projects/bloodshot/README.md).** Then read [MakeMyClip](docs/projects/makemyclip/README.md) for the conversational editing workflow and [FreeCut](docs/projects/freecut/README.md) for the mechanics of pointing at a video.

## What we know so far

On this Mac, Bloodshot took a three-second test video, removed half a second and produced 75 frames at 30 fps. The first frame after the cut matched the intended source picture pixel for pixel. A test sound moved by the same half second. Undo worked and an attempt to undo the wrong version was rejected.

**Live preview failed in that test.** A short render with audio worked. The first prototype can play these short files while we investigate live preview. We still need to compare engines on real speech, captions and moving objects. [Read the experiment and its limits](docs/bloodshot-lab.md).

## Explore all 13 projects

Each link opens a short README with a concrete example, an idea to borrow and a limitation. Each README links to the full source walkthrough.

| What you want to understand | Read these projects |
|---|---|
| How an AI can change a video safely | [Bloodshot](docs/projects/bloodshot/README.md) · [MakeMyClip](docs/projects/makemyclip/README.md) |
| How to choose cuts and keep speech natural | [Auto-Editor](docs/projects/auto-editor/README.md) · [Video Editing Skill](docs/projects/video-editing-skill/README.md) · [Agent Video Editor](docs/projects/agent-video-editor/README.md) |
| How to select highlights and frame a speaker | [AutoClip](docs/projects/autoclip/README.md) |
| How to point, preview and undo | [FreeCut](docs/projects/freecut/README.md) · [Shotcut](docs/projects/shotcut/README.md) · [LosslessCut](docs/projects/lossless-cut/README.md) |
| How to animate titles and captions | [HyperFrames](docs/projects/hyperframes/README.md) · [Remotion](docs/projects/remotion/README.md) · [Remotion Skills](docs/projects/remotion-skills/README.md) |
| How to evaluate an editor under development | [OpenCut](docs/projects/opencut/README.md) |

## Go deeper

- [Architecture](docs/architecture.md) explains the proposed product, selection math, model tools, history and build sequence.
- [Reuse plan](docs/reuse.md) compares what we could adopt, what to study and what to defer.
- [Engineering index](docs/README.md) opens the detailed source studies, Blood language notes and experiments.
- [Reference library](references/README.md) lists the original repositories and explains how to restore the pinned local copies.
