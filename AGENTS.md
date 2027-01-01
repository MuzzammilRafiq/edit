# Edit

Video editing is programming. A film is executable code. The user directs the edit in their coding agent, and the agent owns the creative work. Keep the build deterministic, preserve original media, and let agents use any renderer.

Use Rust for the engine and built-in films. Keep TypeScript in the browser UI. The monitor only plays, pauses, scrubs and refreshes. No in-app AI, editing controls, fixed effect catalog or MCP editing tools.

This is early alpha. Prefer a simpler design over backward compatibility.

This repository builds Edit. User projects get [their own instructions](template/AGENTS.md). Use the [make-video skill](template/.agents/skills/make-video/SKILL.md) for video work. Run `npm run playground` to test the real initialization flow in the Git-ignored `playground/` folder, and `npm test` to check the toolchain and player.
