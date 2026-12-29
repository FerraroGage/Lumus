# Changelog

## 1.12.1

- Pick your microphone and your speakers in Settings, under Sound. Lumus used to take only what Windows had set
- Find my microphone: speak for a few seconds, and Lumus takes the one that hears you best. A bar for each one moves as you speak
- When live mode hears nothing, it listens with your other microphones and changes to the one that hears you
- Quiet microphones are heard too
- Lumus answers the question whether it may use the microphone by itself. In live mode that question could wait where nobody sees it, and then nothing was heard
- When a microphone is off, blocked or in use, Lumus now says which of these it is
- A browser download no longer hands over a wrong file when the browser saves one of its own pages beside it

## 1.12.0

Faster answers

- Models that can guess words ahead now write several at once. The answers stay the same
- The model that sorts your messages no longer makes the chat model forget what it has read, so long chats answer much sooner
- A small model answers easy questions and a big one hard ones, by itself. With two graphics cards each keeps its own, ready at the same time
- Team jobs do the parts that do not need each other at the same time
- Lumus loads the model and reads the chat while you are still typing
- Make faster, on the Models page, tries a few ways to run a model on your PC, shows the words per second before and after, and keeps the quickest
- Smaller models are read into memory when Lumus opens, up to 8 GB each at first, so switching is quick. You can change the limit
- Lumus opens without waiting for the graphics driver and shows your last chat right away
- Below each answer you see how quick it was

New in the chat

- Paste pictures, such as snips, with Ctrl+V, and drop files anywhere on the window
- Attach PDF, Word, PowerPoint, Excel, OpenDocument and e-book files
- Memory: tell it something about yourself and it knows it in later chats. See, change and delete each line in Settings
- Your notes: pick folders the chat may search when you ask about them
- Compare: several models answer the same question side by side
- Change a message and ask again, answer again with another model, or go on from any answer in a new chat
- Read any answer aloud, or all of them
- Type / for shortcuts such as /summarize and /quiz, and write your own in Settings
- Search the words in all chats, pin chats, save them as a file, and press Ctrl+K to find or do anything

Free AI services and voices, in Connectors

- Google Gemini, Groq, OpenRouter, NVIDIA, Mistral, Cohere, SambaNova, Ollama Cloud, OVHcloud and your own FreeLLMAPI. When one has had enough for the day the next one answers, and then your own models. Each says what it does with your words before you connect it
- Voices from ElevenLabs and Fish Audio
- Web search, DeepWiki, Context7 and Hugging Face without an account, and Todoist and Airtable
- Borrowing a graphics card takes fewer steps: Lumus notices the link as soon as it is copied and connects

Your phone

- Connect the Android app by scanning one code. It then talks straight to your PC in your Wi-Fi, encrypted
- Also away from home, if you turn it on: through a free Cloudflare tunnel. The phone finds the PC again by itself
- Pick any model on the PC from the phone
- All of this needs version 1.12.0 of the Android app, which is not out yet. The Android download is still 1.10.0

A new look

- The lamp of Lumus hangs on its cord. It lights up while a model is loaded, glows while one works, swings when something happens, and its chain switches between light and dark
- Eight sets of colors, a color of your own for buttons, bigger or smaller text, and calmer or no movement
- Settings are in ten parts with a search box

Live mode, from 1.11.0, comes out with this version too: talk with Lumus and let it use the PC, all on your PC. It is off until you turn it on in Settings. "Stop" now also works when the dictation writes it in another alphabet.

Not tested yet: real speed on graphics cards, the services with real keys, and the phone connection on a real phone.

## 1.11.0

Only the Windows app is new.

- Live mode: talk with Lumus and let it use the PC. Turn it on in Settings, under Live, then press Ctrl+Alt+L. It can open apps and websites, click, type, scroll, control the volume and music, and find, read and write files. Everything runs on your PC
- Talk over it to interrupt. Esc or the word "stop" ends what it is doing
- Listen for "Hey Lumus" keeps the microphone on while Lumus is open. It is off at first
- Opening apps and websites happens right away. It asks before it sends, posts, deletes, moves or replaces something. Buying, installing and running commands need a click
- It never types into password boxes, never types card numbers, and stays out of terminals, the registry, Windows Security and password managers. The app checks this, not the model
- Deleted files go to the Recycle Bin
- Whole PC, in the same place, lets live mode use files outside of your projects folder and lets coding chats read them. It is off at first. Folders with passwords, keys and app data stay closed

## 1.10.0

- Sort the models on the Models page: fastest, best quality, a mix of both, quality or speed for the size, smallest download, or least memory. On Android the search on Hugging Face can be sorted too
- Quality is an estimate from the size of a model, not a test. Speed is an estimate too, until the Android app has timed a model on your phone

Android only:

- More quick chat models: LFM3 1.7B, LFM2.5 1.2B and LFM2.5 350M. The list now has the quick ones first
- Find a model searches Hugging Face for chat models that fit the phone, or opens one from a link you paste. It has to be a .litertlm file, and not one that asks you to accept terms first
- Uncensored models have a switch of their own in that search. It is off at first
- Optimize, on each chat model you have, times it on the graphics chip and with different numbers of processor cores, and keeps the quickest
- Phones with the Tensor G5, such as the Pixel 10, can run Gemma 4 E2B on their AI chip. It is a separate download under Models
- The assistant keeps its model ready for a while instead of loading it each time it opens, and reads its instructions while you still speak. Chats get the model ready when you tap the message box
- Gemma 4 should write faster on the graphics chip: a small part of it writes ahead and the rest checks
- A graphics chip that failed once is tried again after an update, not left out for good
- Voices from Fish Audio start while the rest of the sentence is still on its way, and the next sentence is fetched early
- Each model shows which chip it ran on and how long its first word took

Not tested yet: the AI chip and the graphics chip on a real phone, and the quicker start of voices with a real Fish Audio key.

## 1.9.0

- Write the next message while Lumus is still answering. It waits above the message box and is sent when the answer is done. Edit it or take it out until then. After you press Stop, or when something goes wrong, the queue waits until you press Send now
- Lumus can ask you questions, with answers to pick or a line for your own. Say "interview me" to have it ask one thing after another. You can skip questions, or switch them off in Settings, under What the AI can do

## 1.8.0

- Borrowing a GPU is easier: open the page from Lumus, press play, copy the link and come back. Lumus on Windows and Android then connects by itself
- The notebook picks a model that fits the card, so there is nothing to choose
- Kaggle works as well as Google Colab, and any Linux computer with an NVIDIA card with one line to copy
- A borrowed GPU stops after 30 minutes without a question, and Colab gets it back, so free hours are not used up for nothing. Stop GPU in Lumus does the same right away. Kaggle goes on counting until you also press Stop session there
- A Looped models section on the Models page, for models that run some of their layers several times. Inkling 2 Mini works now. Dory 2.0 from NVIDIA and SenseNova Loop are listed and unlock once the engine, llama.cpp, can run them
- New switches in Settings, under Without asking: run commands, open websites, change its own system prompt, or do everything. All are off until you turn them on
- The Copy the link button in the notebook also works where the browser blocks the newer way to copy

Google limits using Colab from other apps on its free plan and can end the session.

Not tested yet: the notebook on a real Colab or Kaggle machine.

## 1.6.1

Only the Android app is new. The Windows app is the same as 1.4.0.

- The app updates itself. It looks for a new version on Wi-Fi, checks it and installs it while Lumus is not in use. Android asks you to confirm the first one. You can switch this off in the settings
- Fish Audio gets up to a minute per sentence instead of 20 seconds, and a second try when the connection breaks off. Before, both ended in "Fish Audio cannot be reached"
- When a chosen voice does not read, Lumus says why. Before, it went over to the phone's own voice without a word when the key was missing or the sound could not be played
- Saving a Fish Audio key now has a word spoken, so a problem shows right away
- Find a voice also shows the voices you made at Fish Audio, and finds a link inside a longer text

Not tested yet: speaking with a real Fish Audio key.

## 1.6.0

Only the Android app is new. The Windows app is the same as 1.4.0.

- Reading aloud and the assistant can use voices from Fish Audio, with a key from a free account. Lumus only uses its free model, which has limits that Fish Audio sets
- Find a voice in the app by words such as warm or British, hear samples, and use it everywhere or for one profile. A link to any other voice at Fish Audio works too

Not tested yet: speaking with a real Fish Audio key.

## 1.5.1

- Android: the assistant no longer drops its answer and listens again when the dictation of the phone reports an error late

## 1.5.0

Only the Android app is new. The Windows app is the same as 1.4.0.

- Lumus can be the assistant of your Android phone. Hold the power button or swipe up from a corner, speak, and the chat model on the phone answers aloud. Pick it in Settings, under Phone assistant
- The assistant sets timers and alarms, switches the flashlight and opens apps, when asked in English
- Keep talking, or go on with the same chat in the app
- Profiles: talk to a butler, a coach, a study helper or anyone you make up. Each has a name, a manner and a voice, and the assistant uses the one you pick
- Reading aloud can use a voice from your own ElevenLabs account, one you cloned too. The text it reads then goes to ElevenLabs. Without internet or credits the phone's own voice reads

Not tested yet: all of this on a real phone, and ElevenLabs with a real account.

## 1.4.0

- The Android app runs models on the phone itself, without the internet once they are downloaded: chat, questions about photos, pictures, and small games and pages you can run right away
- It checks the memory, chip and free space of the phone, suggests what fits, says how well each model will run and shows the speed it measured
- On the phone you can also have answers read aloud, dictate, keep a page of your pictures, save and share them, and give your own instructions. The remote GPU still works
- Programs made for Ollama can use your models: switch it on in Settings, under Connections
- Other programs can also draw, read aloud, take dictation and make embeddings, and use the newer OpenAI format that Codex speaks
- Your own models: give a model a name and a prompt, chat with it and use it from other programs
- Dictation: press the microphone in the message box and speak, in 25 European languages, on your PC
- Let other devices in your home network use your models, with your key
- Two new small models on the Models page: Parakeet v3 for dictation and Qwen3 Embedding, which lets other programs search by meaning

Not tested yet: the Android app on a real phone, above all its speed and the use of the graphics chip, and the microphone in the Windows app.

## 1.3.0

- Two graphics cards: pick your main card, and let each card run its own model so chat, code and pictures can work at the same time. A model too big for one card uses both, and one that does not load on both falls back to the main card
- Built-in graphics are left out when a model spreads over two cards, and pictures always use the main card
- Models you use are read into spare memory ahead of time, so switching does not wait for the disk
- Claude Code: the separate page is gone. One Connect button on the Connectors page installs it if needed and connects it
- Claude Code: connections made by older versions are brought up to date by themselves, another free port is used when the usual one is taken, and a changed port works without a restart
- Claude Code: no longer mistakes the Claude desktop app for Claude Code, and gets a sign of life while a model loads or reads a long prompt
- Claude Code: finds the copy inside the Claude desktop app, skips programs that are only called claude, and tests the connection right after making it. If something is wrong, the Connectors page says what, with details to copy
- The Claude connector for the chat opens the sign-in when Claude Code is not signed in
- Hidden desktop: the browser and the commands of the AI work on a second desktop in the background, so no windows open while you work. Show window brings the browser up for signing in
- The browser can download files. It asks for each one, saves it in Downloads and never opens it
- Remote GPU: chat and code with a model on Google Colab or another computer with an NVIDIA card. A notebook sets it up and gives a link to paste. Your own models take over when it is gone
- An Android app that chats with the same remote GPU
- LTX 2.3, a larger video model that makes sound along with the picture, for PCs with a 16 GB card and 32 GB of memory. The Models page offers it when it fits. Getting it also updates the picture engine
- A video is kept when the engine crashes while closing after it was saved
- The app moves more: the message box glides into place, new messages, pages, lists, dialogs and notices ease in and out, one highlight slides between choices, and videos in the Library play when you point at them. It follows the reduced motion setting of Windows
- Quicker to react: switches and menus change at once instead of waiting for the save, and long answers leave time for clicks and scrolling while they are written

Not tested yet: the hidden desktop on a real Windows PC, the new ways to use two real graphics cards, LTX 2.3 on a real graphics card, the notebook on a real Colab machine, and the Android app on a real phone.

## 1.2.0

- Claude Code can make pictures, videos, speech and game sounds on your PC and save them straight into your project. It opens Lumus by itself when it needs it, makes several at once, starts videos from a picture, and does not give up on slow work.
- Adding the tools now also works when you only have the Claude desktop app. If you added them before, press Reconnect on the Claude Code page.
- Game sounds: coins, jumps, explosions and nine more, instantly and without a model. They are in the Library, and the coding model can put them in the games it makes.
- Make it move: turn a picture in the Library into a short video
- Four more like this: new versions of a picture you like
- Search in the Library
- With two graphics cards, a chat model that fits on one card now stays on the faster one instead of being split. On our test PC answers came 2.5 times as fast. Lumus times the cards the first few times it starts.
- With two graphics cards of different sizes, pictures and videos are now planned for the memory of the smaller one, as that may be the one doing the work
- Questions from Claude Code to a local model no longer think without a limit

Tried on a PC with an RTX 3080 and a Radeon RX 9060 XT together. Signing in to the real online services is still untested.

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
