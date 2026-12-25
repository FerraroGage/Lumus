# Changelog

## 1.2.0

- Two graphics cards: pick your main card, and let each card run its own model so chat, code and pictures can work at the same time. A model too big for one card uses both, and one that does not load on both falls back to the main card
- "Share models" now leaves out built-in graphics, and pictures always use the main card
- Models you use are read into spare memory ahead of time, so switching does not wait for the disk
- Claude Code: the separate page is gone. One Connect button on the Connectors page installs it if needed and connects it
- Claude Code: the connection repairs itself when the port or key changes, another free port is used when the usual one is taken, and a changed port works without a restart
- Claude Code: no longer mistakes the Claude desktop app for Claude Code, and gets a sign of life while a model loads or reads a long prompt

Not tested yet on a PC with two real graphics cards.

## 1.1.0

- Connectors: the chat can use a web browser (Chrome, Edge or Firefox), Claude, GitHub, Notion, Linear, Jira and Confluence, Sentry, Canva, and any other MCP server you add. All are off until you connect them, and it asks before it changes or sends anything.
- New models: Lumus looks for popular new models on Hugging Face that run on your PC, and your chat model picks the ones worth a look
- Team: one lead model splits a job between several others, checks their work and sums it up
- Effort: choose how long the AI thinks before it answers, from low to high
- A different animation for each kind of work, such as loading, thinking, writing and drawing, with a running clock
- Choose what the AI may do: edit files, run commands, draw, make videos, speak
- Edit the system prompts, or let the chat change its own when you ask it to
- Two graphics cards: share a big model between them, or give text and pictures a card each

Not tested yet: two real graphics cards, and signing in to the real online services. Please report what does not work.

## 1.0.0

First release.

- One chat for everything: answers, code, pictures, short videos and speech
- The chat offers to download a model when it needs one, then finishes the job
- Coding in a folder you choose, with changes shown first, live preview and undo
- 20 models to pick from, including uncensored ones, plus search on Hugging Face and your own files
- Claude Code on local models, and local models as tools inside Claude Code
- Installer and uninstaller for Windows, and updates that download by themselves and install when you close the app

The installer is not signed yet, so Windows may warn before opening it.
