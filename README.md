# Lumus

An app for running AI models on your own PC, with a smaller one for Android phones. Ask for anything in one chat: an answer, a game, a picture, a short video, something read aloud. It can use your web browser, GitHub and other services when you let it, and it connects to Claude Code. Your chats and files stay on your computer, unless you connect a remote GPU or an online service.

**[Download for Windows](https://github.com/FerraroGage/lumus/releases/latest/download/Lumus-Setup-x64.exe)** · **[Download for Android](https://github.com/FerraroGage/lumus/releases/download/v1.10.0/Lumus-Android.apk)** · [website](https://ferrarogage.github.io/Lumus/).

![A chat in Lumus, with the lamp in the corner lit because a model is loaded](docs/chat.png)

## How it works

You type in one box. The chat model reads each message and decides who should handle it:

- it answers questions itself
- a game, website, script or change to your files goes to the coding model
- pictures, videos and speech each go to a model made for that

If you ask for something and the right model is not on your PC, the chat offers to download one that fits your hardware. Say yes and it finishes the job when the download is done.

If you have a small and a big chat model, the small one answers what is easy and the big one what is hard. With one graphics card they take turns, and make room when a picture or video is being made. With two cards, each can keep its own model ready at the same time. You can also choose who answers from the menu under the message box.

For bigger jobs, pick **Team** in that menu. One lead model plans the work, gives each part to the model that suits it, checks the results and sums up. In Settings you choose the lead and its helpers.

## Install

1. Download and open `Lumus-Setup-x64.exe`. It installs for your user only and does not need admin rights.
2. The installer is not signed, so Windows SmartScreen may say it does not know the app. Choose **More info**, then **Run anyway** if you got the file from this page.
3. On first start, Lumus looks at your graphics card and memory and suggests models that fit. Press Download.

To remove it, use Installed apps in Windows Settings. Your chats, pictures and models are kept unless you tick the box to delete them.

### What you need

Windows 10 or 11, 64-bit, and 16 GB of memory. A graphics card with 8 GB or more makes a big difference. Without one, everything but video still runs, but expect to wait. Most models take from 3 to 35 GB of disk space each. The voice takes 145 MB.

## Using it

**Games and code.** Ask for what you want. Lumus makes a folder in Documents, or use Open folder to work on a project you already have. It shows each change before saving and asks before it runs any command. Web pages and games open in the preview next to the chat, and if the page reports an error you can send it back with one click. Undo puts the files back the way they were before a message.

**Files and snips.** Paste a picture with Ctrl+V, drop files on the window, or press the clip. Lumus reads PDF, Word, PowerPoint, Excel, OpenDocument, e-books and any text.

**Memory and notes.** Tell it "remember that I ..." and it knows that in later chats. Under Settings, Memory and notes, you see every line and can add folders it may search when you ask about your own notes. All of it stays on your PC.

**More from an answer.** Below each one you can copy it, hear it, get it again from another model, compare several models, or go on from there in a new chat. Point at your own message to change it and ask again.

**Shortcuts.** Type / in the message box for texts you use often, such as /summarize. Ctrl+K finds chats and does things from anywhere. Ctrl+N starts a new chat.

**Pictures.** Ask in the chat. To set the shape, steps and seed yourself, use Draw with exact settings in the Library.

**Videos.** Ask in the chat. Clips are up to 5 seconds long. This needs a graphics card with at least 4 GB, and a clip can take several minutes. LTX 2.3 also makes the sound, so say what should be heard. It is a 24.5 GB download for PCs with a 16 GB card and 32 GB of memory. The smaller Wan models are silent. The Models page tells you when a better video model fits your PC.

**From a picture.** Open a picture in the Library to turn it into a video or to get four more like it.

**Game sounds.** The Library has twelve kinds of short retro sounds, such as a coin or an explosion. The coding model can add them to games it makes.

**Speech.** Ask to hear something, or paste text and ask for it to be read. There are ten voices, in English only, and they work without a graphics card. ElevenLabs and Fish Audio can read instead, in many languages, once you connect them.

Everything you make is kept in the Library.

**Models.** The Models page marks each one as running well, running slowly or too big for your PC. You can sort them by speed, quality, download size, memory, or quality and speed for the size. Quality and speed there are estimates, not tests. There are uncensored versions of several chat models. You can search Hugging Face for any other GGUF model or add a file you already have.

**Make faster.** On each chat model you have, this tries a few ways to run it on your PC and keeps the quickest. It takes some minutes and shows the words per second before and after.

**New models.** The top of the Models page shows popular new models that run on your PC, picked by your chat model with a remark on each. Nothing downloads until you press Get. Nobody has tested them with Lumus.

**Connectors.** Turn these on in the Connectors page, then just ask, for example "find the opening hours on this site" or "list my open issues":

- a web browser: Chrome, Edge or Firefox, separate from yours, with its own sign-ins. It can also download files
- Claude, through Claude Code on your PC
- web search, DeepWiki, Context7 and Hugging Face, without an account
- GitHub, Notion, Linear, Jira and Confluence, Sentry, Canva, Todoist and Airtable
- any other MCP server, by its web address or as a program on your PC

Lumus asks before it uses a new site, fills something in, or changes or sends anything. It asks before each download, saves the file in Downloads and never opens it. It never types passwords or card numbers. Gmail and Google Drive have no connector of their own, but you can sign in to them in the browser window.

**Free AI services.** Connect Google Gemini, Groq, OpenRouter, NVIDIA, Mistral, Cohere, SambaNova, Ollama Cloud or OVHcloud with a free key, or your own [FreeLLMAPI](https://github.com/tashfeenahmed/freellmapi). Choose whether they answer only when you pick them, for hard questions, or always. When one has had enough for the day, the next one answers, and in the end your own models. What you send there leaves your PC, and some of them train on it: Lumus shows what each says about that before you connect it.

**Hidden desktop.** The browser and the commands of the AI run on a second Windows desktop in the background, so no windows open while you work. Press **Show window** on the Connectors page to sign in to a site, and close the window when you are done. You can turn this off on the same page. Windows still asks before a program gets admin rights.

**Effort.** The menu under the message box sets how long the AI may think before it answers. Auto thinks only when a question looks hard. High is slower and helps most with hard questions and code. The same model does all of them, but a model that cannot think ignores it.

**What it may do.** In Settings you can switch off editing files, running commands, pictures, videos and speech. You can also edit the system prompts there. If you let it change its own, tell the chat "from now on, ..." and it writes the new prompt for you to approve.

**Two graphics cards.** In Settings, under Speed and hardware, pick your main card and how to use them:

- **Both, multitask**: each card runs its own model, so chat, code and pictures can work at the same time. A model too big for one card uses both.
- **Both, one model**: one big model at a time, with the small one beside it when there is room. If it fits on one card it stays there, as that is faster. Bigger ones spread over both.
- **Main only**: the other card stays free.

If a model does not load on both cards, Lumus uses the main one.

**Quick switching.** Lumus reads the models you use into spare memory, so switching between them does not wait for the disk. Other models up to 8 GB follow, the smallest first, as long as there is room. You can change that size. Windows takes that memory back when another program needs it. You can turn this off in Settings.

**Claude Code.** On the Connectors page:

- **Connect** adds your local models to your normal Claude Code, in the terminal or the Claude desktop app. Then ask Claude for what you need, for example "draw a title screen and save it in assets", and it makes pictures, clips, speech and game sounds on your PC and puts them in your project. It opens Lumus when it needs it and never replaces a file that is already there. If you have neither, it opens the installer of Claude Code first.
- **Choose a folder** starts Claude Code on your local coding model. This only affects the window it opens.

**Borrow a GPU.** Chat and code with a model that runs on another computer's graphics card. On the Connectors page, press Connect under Borrowed graphics card, open Google Colab from there, press play and copy the link. Lumus notices it, connects and comes back to the front. Kaggle works too, and any Linux computer with an NVIDIA card. The model is picked to fit the card. Claude Code uses it too. Pictures, videos and speech stay on your PC, and if the other computer goes away, your own models answer.

- It stops after 30 minutes without a question, to save your free hours, or when you press **Stop GPU**. On Kaggle, also press **Stop session** there.
- Google limits using Colab from other apps, above all on its free plan, and can stop the session or restrict your account. Read [its rules](https://research.google.com/colaboratory/faq.html) first.
- Colab sessions end by themselves, and each start gives a new link.
- Have your own Linux computer with an NVIDIA card? Run `python3 remote/lumus_remote.py --model owner/repository/file.gguf` there.

**On your phone.** The Android app in `mobile` runs models on the phone itself, without your PC and without the internet after the download. It looks at the phone's memory, chip and free space, suggests what fits and says how well each model will run. It can:

- chat, answer questions about photos and write small games and pages you can run right there
- draw pictures: write "draw ..." or press Draw. They are kept under Pictures, and you can save or share them
- find more chat models on Hugging Face, or take one from a link you paste, if it comes as a .litertlm file
- time a model in every way the phone can run it and keep the quickest
- read answers aloud and take dictation, with what is built into the phone
- be the assistant of the phone: hold the power button, speak, and hear the answer. It also sets timers and alarms, switches the flashlight and opens apps, in English
- keep profiles, such as a butler or a coach, each with its own manner and voice
- read with a voice from Fish Audio, with a free account, or from your own ElevenLabs account
- chat with the models on your PC, or with the same remote GPU as the PC

**Connect your phone to your PC.** On the PC, press Connect a phone on the Connectors page. In the phone app, press Scan the code. That is all: from then on the phone uses the models of your PC whenever both are in the same network and Lumus is open. The connection is encrypted, and the phone recognizes your PC by a fingerprint in the code. Turn on **Also away from home** to reach your PC from anywhere through a free Cloudflare tunnel. The scanner comes from Google Play services; without them, point the camera app of the phone at the code.

To make it the assistant, open Settings in the app, press Make Lumus the assistant, tap Digital assistant app and pick Lumus. It cannot answer to a wake word, and a locked phone has to be unlocked first.

Open the downloaded file on the phone and allow your browser to install apps when Android asks. It needs Android 8 or newer, a 64-bit phone and at least 3 GB of memory, or 6 GB for pictures. Videos, connectors and work on project files need the PC.

**Your own models.** On the Models page, press **Make one** to give a model you have a name and a prompt of its own, such as a tutor or an editor. Chat with it from the menu under the message box, or use it from other programs by its name.

**Questions and a queue.** Lumus can ask you things before it starts, with answers to pick from. Write "interview me" for a longer round. While it is answering, you can already write the next messages; they are sent one after another.

**Live mode.** Turn it on in Settings, under Live mode. Press Ctrl+Alt+L, or switch on "Hey Lumus", and tell it what to do: "open Spotify and play some jazz", "find my history essay", "scroll down". It needs the dictation and the voice model. It opens apps and websites right away, asks before it sends, deletes or changes something, and wants a click before it buys, installs or runs a command. Esc stops it. It finds buttons by the names that programs give them, so it cannot click in most games. The word lists for buttons are English, so watch it more closely in programs in another language. If it does not hear you, press **Find my microphone** in Settings, under Sound.

**Without asking.** In Settings, under What the AI may do, you can let Lumus run commands, open websites, change its own system prompt or do everything without a question. All of it is off at first.

**Dictation.** Press the microphone in the message box, speak, and press it again. The model for it is a 670 MB download, understands 25 European languages and runs on your PC. The recording is not kept.

**Other programs.** In Settings, under Other programs:

- Programs that know OpenAI or Anthropic use the address and key shown there. That covers chat, code, pictures, reading aloud, dictation and embeddings. Sound goes in and out as WAV.
- Programs that only know Ollama work after you switch on **Programs made for Ollama**. Lumus then answers where Ollama would be. Get and delete models in Lumus itself, not from those programs.
- **Let other devices in** opens the first address to your home network. The key is still needed, but the connection is not encrypted.

## Good to know

- It cannot make music, and the only sound effects are the short game sounds.
- Local models are weaker than the big online ones. A 4B or 9B model makes simple games and scripts. Larger projects need a 24 GB card and a 27B model, and even then you should read what it wrote.
- Claude Code sends long instructions, so the first answer from a local model can take minutes.
- Commands you approve run with your normal user rights. Read them first.
- Web pages and services can contain text that tries to trick an AI. Lumus treats what it reads as information and asks before acting, but read what you approve.
- Uncensored models do not refuse much. You are responsible for what you do with them.
- Each model has its own licence, shown in the list.

## Privacy

There is no account and no tracking. Lumus goes online to download models from Hugging Face and engines from GitHub and PyPI, to look for new models there, and to get new versions of itself. You can turn the last two off. Connectors go online too, once you connect them: what you ask Claude goes to Anthropic, and requests to a service go to that service. A free AI service or a voice you connect gets the questions or texts you send there. If you turn on Also away from home, what your phone and PC say to each other passes through Cloudflare, and Lumus leaves an encrypted note with its current address on ntfy.sh. A remote GPU gets what you type, the files it needs to read and the chat so far, through a Cloudflare tunnel to the computer it runs on. Sign-ins are stored encrypted for your Windows account. The local server only accepts connections from your own PC and needs a key, unless you let other devices in or switch on the address for Ollama programs, which has no key but turns away websites and other devices. The Android app finds and downloads its models on Hugging Face, which sees what you search for there. It gets new versions of itself from GitHub, which you can switch off. Chats and pictures stay on the phone, and only your PC or a remote GPU sees what you write to it. Dictation on the phone uses the phone's own service, which may go online. With a voice from Fish Audio or ElevenLabs, the text that is read aloud goes to that service, which may keep it. Your key for it is stored encrypted on the phone.

Everything is kept in `%LOCALAPPDATA%\Lumus`.

## Build it yourself

You need [Rust](https://rustup.rs), [Node.js](https://nodejs.org) 22 and Python 3 on Windows.

```powershell
scripts\build.ps1
```

This makes `target\Lumus-Setup-x64.exe`. To run the tests:

```powershell
cargo test -p lumus-core
cargo test --manifest-path installer/Cargo.toml
```

The Android app needs Java 25, Gradle 8.14.9 and the Android SDK:

```bash
cd ui && npm ci && npm run build:mobile
cd ../mobile && gradle assembleRelease
```

After a change to `remote/lumus_remote.py`, run `python scripts/notebook.py` to update the notebook.

`crates/core` has all the logic and no window, `app` is the window, `ui` is what you see in it, and `installer` is the installer. The models offered are listed in `catalog/catalog.json`.

The app also builds and runs on Linux with `cargo run -p lumus` after `npm ci && npm run build` in `ui`, but there is no Linux package. macOS is untested.

## Licence and credits

MIT. Text models run on [llama.cpp](https://github.com/ggml-org/llama.cpp), picture and video models on [stable-diffusion.cpp](https://github.com/leejet/stable-diffusion.cpp), and voices on [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx). The app downloads them from their own releases. The Android app contains [LiteRT-LM](https://github.com/google-ai-edge/LiteRT-LM) and [ONNX Runtime](https://github.com/microsoft/onnxruntime). The window uses [Tauri](https://tauri.app) and the installer uses [egui](https://github.com/emilk/egui). The signs of services come from [Simple Icons](https://simpleicons.org) and belong to their owners. The typefaces are Source Serif 4, Hanken Grotesk and JetBrains Mono, under the Open Font License.

Lumus is not made by or connected to Anthropic. Claude is a trademark of Anthropic.
