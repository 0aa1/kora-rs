<p align="center">
  <img src="docs/assets/banner.svg" alt="KORA — Keep Offline, Reason Anywhere" width="100%">
</p>

<p align="center">
  <a href="#"><img alt="Rust" src="https://img.shields.io/badge/Rust-2021-orange?logo=rust"></a>
  <a href="#"><img alt="Platform" src="https://img.shields.io/badge/platform-Windows-0078D6?logo=windows"></a>
  <a href="LICENSE"><img alt="License" src="https://img.shields.io/badge/license-Apache--2.0-blue"></a>
  <a href="#security-model"><img alt="Offline first" src="https://img.shields.io/badge/offline-first-50dc8c"></a>
  <a href="#roadmap"><img alt="Status" src="https://img.shields.io/badge/status-in%20development-ffbe46"></a>
</p>

<p align="center"><b>A personal AI assistant that runs on your own computer, speaks Turkish, Arabic and English, and can take over the mouse to finish a task for you — written in Rust.</b></p>

<p align="center">
  <img src="docs/assets/kora-demo.gif" alt="KORA desktop app demo" width="90%">
</p>

> **Status: early development (v0.1.0-alpha).** The core is tested; voice listening and Live Control are experimental and still being tested on Windows. Feedback and issues are welcome.

---

## Why KORA

Most assistants send everything you say to a server. KORA does the opposite:

- **Offline by default.** The model (Qwen3‑4B) runs locally through llama.cpp, bound to `127.0.0.1` and protected by a fresh random token on every start. Nothing leaves the computer.
- **Online when you choose.** One click switches to a cloud model and web search. Every outgoing message first passes a sensitive‑data guard; passwords, API keys, IDs, card numbers, IBANs and e‑mails are blocked before they leave.
- **Three languages.** Turkish, Arabic and English: KORA detects the language you write in and answers in it.
- **Live Control.** Describe a task, click **Start**, and KORA watches the screen and uses the mouse and keyboard until it is done. Touch the mouse and it stops instantly.
- **The model is never the authority.** Every action goes through a fail‑closed policy written in plain Rust. A model answer cannot shut down your PC, delete a file or change a setting on its own.

## Features

| | |
|---|---|
| **Holographic interface** | A native Rust window (egui) with a 3D particle core that changes colour and motion with KORA's state: ready, listening, thinking, speaking, live control, stopped. |
| **Voice** | Offline wake word ("Kora") and speech recognition with Vosk; spoken answers with the system's offline voices. Audio is never stored or sent. |
| **Live Control** | Screen → local vision model → one safe step → screen again. Sending, deleting, buying, submitting or installing waits for your click. Password fields, banking and security settings are never touched. 60‑step limit per task. |
| **System control** | Read system status, lock the PC, change the volume, open allow‑listed apps. Shutdown and restart need a one‑time click in the local window. No user text ever reaches a command line. |
| **Reminders & assignments** | "10 dakika sonra su içmeyi hatırlat", "remind me in 2 hours to call mom", "ödev ekle veri yapıları ödevi cuma", daily brief. |
| **Modes** | Normal, Student (teaches instead of solving), Work, Class (quiet), Exam (no notifications), Night. |
| **Work journal** | A daily Word file of what KORA did, with secrets redacted, written atomically. |
| **Emergency stop** | Say "KORA dur", press the red button or `Ctrl+Alt+Shift+F12`: the model stops, the token is deleted and KORA locks until you type the unlock sentence at the computer. |

## Architecture

```mermaid
flowchart LR
    U([You]) -- text / voice --> APP[kora-app<br/>egui window · voice · live control]
    APP --> CORE[kora-core]
    subgraph CORE[kora-core]
        R[Command router<br/>modes · system · reminders] --> P{Policy<br/>fail-closed}
        R --> L[Language detection]
        L --> M[Model client]
        M --> G{Sensitive-data<br/>guard}
    end
    P -- allowed --> SYS[Allow-listed OS actions]
    P -- needs click --> C[Consent card<br/>local window only]
    M -- offline --> LL[(llama.cpp<br/>127.0.0.1 + token)]
    G -- online, clean --> CL[(Cloud model /<br/>web search)]
    APP -- screenshot --> LV[Live Control<br/>gate per step] --> M
```

```
crates/
├── kora-core/      # no GUI: policy, sensitive guard, commands, reminders, LLM clients, live-control brain
│   └── src/{assistant,policy,sensitive,system,reminders,llm,live,lang,fold,journal,config}.rs
└── kora-app/       # the Windows app: window, holographic core, engine supervisor, voice, live-control hands
config/
├── runtime.json          # model, modes, voices, allow-listed apps
└── security-policy.json  # secrets, hard denies, approvals, sensors, network, emergency stop
```

## Security model

KORA treats the language model as untrusted. The rules live in [`config/security-policy.json`](config/security-policy.json) and [`kora-core/src/policy.rs`](crates/kora-core/src/policy.rs):

- **Hard denies, always:** BIOS/UEFI, firmware, boot and Secure Boot/TPM changes, disk format, disabling the firewall or antivirus, credential or cookie extraction, changing its own permissions.
- **Needs an explicit request and a final click:** shutdown, restart, delete, send, upload, install, remote access, starting Live Control, risky Live Control steps.
- **Sensors:** camera and screen only with temporary permission; clipboard off.
- **Secrets:** `.env`, SSH keys, `.pem/.pfx/.kdbx`, browser profiles and cloud credential folders are protected paths; secret environment variables are stripped from every child process.
- **Remote (paired phone):** read‑only and protective actions only.
- **Unknown actions fail closed.**

## Getting started

Requirements: Windows 10/11, [Rust](https://rustup.rs), a llama.cpp build (`llama-server.exe`) and a GGUF model.

```powershell
git clone https://github.com/abdulaziz-1akraa/kora-rs
cd kora-rs
# put llama-server.exe in bin\ and Qwen3-4B-Q4_K_M.gguf in models\
cargo run --release -p kora-app --features "voice live"
```

Optional:

- **Speech recognition:** build with `--features stt`, put `libvosk.dll` (and its three MinGW DLLs) next to the exe and the Vosk model in `speech\models\`.
- **Reuse an existing folder:** set `"assets_dir"` in `config/runtime.json` to a folder that already has `bin\`, `models\` and `speech\` (e.g. `".."`), so the model is not copied.
- **Live Control vision:** a vision model (e.g. Qwen2.5‑VL) served by llama.cpp with its `mmproj`, or online mode.
- **Online mode:** set `KORA_CLOUD_API_KEY` and pick a provider in `config/runtime.json` (any OpenAI‑compatible endpoint or Anthropic). Then say "çevrimiçi ol" and click **Approve**.

Run the tests:

```bash
cargo test --workspace --no-default-features
```

## Commands to try

| Türkçe | English |
|---|---|
| `öğrenci moduna geç` | `go online` |
| `10 dakika sonra su içmeyi hatırlat` | `remind me in 2 hours to call mom` |
| `yarın saat 9:30'da sunumu hatırlat` | `lock the screen` |
| `ödev ekle veri yapıları ödevi cuma` · `ödevlerim` | `system status` |
| `sistem durumu` · `bilgisayarı kilitle` | `take over open Notepad and write hello` |
| `canlı kontrol Not Defteri'ni aç ve merhaba yaz` | `search the web for Rust egui` |
| `internette ara Rust egui` (online) | `stop kora` |
| `KORA dur` | |

## Roadmap

- [x] Rust core with policy, sensitive‑data guard, reminders and three languages
- [x] Native holographic interface
- [x] Live Control with a per‑step safety gate
- [x] Offline and online modes
- [ ] Open evaluation of small local models in Turkish, Arabic and English
- [ ] Owner‑only phone access over Tailscale
- [ ] Right‑to‑left text shaping for Arabic in the interface
- [ ] Signed Windows installer

## Türkçe

KORA, kendi bilgisayarında çalışan, Türkçe, Arapça ve İngilizce konuşan, Rust ile yazılmış kişisel bir yapay zekâ asistanıdır. Varsayılan olarak internetsiz çalışır; istersen tek tıkla çevrimiçi moda geçer, ama giden her mesaj önce hassas bilgi kontrolünden geçer. **Canlı Kontrol** ile görevi anlatırsın, KORA ekrana bakıp fareyi ve klavyeyi kullanarak işi bitirir; fareye dokunduğun an durur.

## العربية

<div dir="rtl">

كورا مساعد ذكاء اصطناعي شخصي يعمل على حاسوبك، ويتحدث التركية والعربية والإنجليزية، ومكتوب بلغة Rust. يعمل دون إنترنت افتراضيًا، ويمكن تفعيل الوضع المتصل بنقرة واحدة مع فحص كل رسالة صادرة لحماية البيانات الحساسة. ومع **التحكم المباشر** تصف المهمة فيرى كورا الشاشة ويستخدم الفأرة ولوحة المفاتيح لإنجازها، ويتوقف فور لمسك للفأرة.

</div>

## License

[Apache‑2.0](LICENSE). Qwen3 models are Apache‑2.0; llama.cpp is MIT. The idea of a voice‑first holographic assistant was inspired by the MIT‑licensed [jarvis](https://github.com/ehteshambuildagents/jarvis) project; KORA's code is written from scratch.
