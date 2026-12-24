# Omni-STT

Real-time subtitles over everything, from your speakers or your microphone.

![Omni-STT running over a video](.github/screenshot.jpg)

Omni-STT listens to sound - what your speakers are playing, what your
microphone hears, or several of those at once - recognizes the speech and draws
it as subtitles on top of whatever is on screen. The overlay is transparent and
click-through, so it sits over a video, a game or a call without getting in the
way of either.

Useful when the audio is bad, when the room is loud, when the speaker is hard to
follow, or any time you would rather read than listen.

## Install

Grab a build from the [Releases page](https://github.com/eoftgge/omni_stt/releases)
and run it. There is no installer - the binary is self-contained, put it wherever
you like.

Antivirus software sometimes flags it, because drawing a click-through window on
top of everything is also what screen-capture malware does. Nothing can be done
about that from this side.

## First run

1. Open **Settings → Speech Engine** and pick a provider. Soniox needs an API
   key and works immediately; Vosk needs a download and works offline. Details
   below.
2. Open **Settings → Audio** and tick what to listen to. Nothing ticked means
   your default output device, which is usually what you want.
3. Close settings. Subtitles appear when someone starts talking.

The tray icon brings settings back and closes the app.

## Audio sources

The list in **Settings → Audio** shows every device the system has, grouped into
**System audio** - what a device is playing - and **Microphone** - what it
hears. Tick as many as you like; they are mixed together and recognized as one
stream. If a ticked device is unplugged, the others keep going, and it rejoins by
itself within about 15 seconds of coming back.

Two useful combinations:

**Your microphone plus system audio.** In a call, the other people come through
your speakers, and you go into your microphone, so ticking both transcribes the
whole conversation rather than half of it. Wear headphones - otherwise your
microphone picks up the speakers as well and every remote phrase is transcribed
twice, a beat apart.

**A virtual audio cable.** Route one application (a voice chat, say) to a
virtual cable such as VB-Cable or VoiceMeeter, and tick only that cable. The
recognizer then hears voices and nothing else - no game audio, no music, no
notification sounds. This is by far the best transcription quality you can get,
and as a bonus the silences between phrases are real silences, so nothing is
sent to a paid provider while nobody is speaking.

If you route audio to a cable you will stop hearing it yourself; send it back to
your headphones with VoiceMeeter, or with *Listen to this device* on the cable's
recording side. If you do the latter, leave your headphones **unticked** - they
now carry the same audio as the cable, and ticking both transcribes everything
twice.

On Windows and Linux, system audio capture works without extra software — on
Linux, pick the PulseAudio monitor source, which shows up in the **Microphone**
group. macOS has no built-in loopback at all and needs a virtual device such as
BlackHole; that route is untested.

## Speech engines

**Soniox**: cloud recognition, accurate, and the only one that
labels who is speaking and can translate as it goes. Needs an API key, which is
kept in the operating system's keychain (Windows Credential Manager, macOS
Keychain, Linux Secret Service) and never written to the config file. Audio
leaves your machine.

**Vosk**: runs entirely on your computer. No account, no network, nothing
leaves the machine. Less accurate, and no speaker labels. The engine and the
language model are not bundled - together they are hundreds of megabytes, and
most people only ever use one provider.

**Voxtral** (experimental): also runs entirely on your computer, but on the
graphics card, and gets close to Soniox in accuracy. Writes punctuation, detects
the language by itself, knows 13 of them. No speaker labels and no translation.
Takes about 4.5 GB of video memory. A recent discrete card is enough; integrated
graphics most likely cannot keep up.

### Setting up Vosk

Pick **Vosk** in *Settings → Speech*, choose a language and a size, and press
**Download**. It fetches the model and the engine library, checks both and fills
in the paths. They go to the `models` folder next to the config unless you
choose another one. Models downloaded before are switched to at once.

The small models are around 50 MB, load in a second and make more mistakes. The
large ones are mostly one to two gigabytes to download and take more memory: the
Russian one needs about 3 GB.

To do it by hand, take `libvosk` for your platform from the
[Vosk releases](https://github.com/alphacep/vosk-api/releases) and any model
from the [model list](https://alphacephei.com/vosk/models), unpack them and
point *Library* and *Model* at them. On Windows keep the `libgcc`, `libstdc++`
and `libwinpthread` DLLs from the archive beside `libvosk.dll`: it will not load
without them.

### Setting up Voxtral

Pick **Voxtral** in *Settings → Speech* and press **Download**. It fetches the
model (2.8 GB) and the engine library, checks both and fills in the paths. They
go to the `models` folder next to the config unless you choose another one. A
download that was interrupted continues where it stopped.

The first start can take half a minute, later ones a few seconds.

To do it by hand, take the
[transcribe.cpp 0.6.0](https://github.com/handy-computer/transcribe.cpp/releases/tag/v0.6.0)
archive for your platform (`cpu-vulkan`, on macOS `metal`; other versions are
refused) and a
[model](https://huggingface.co/handy-computer/Voxtral-Mini-4B-Realtime-2602-gguf),
of which `Q4_K_M` is enough. Point *Library* at `transcribe.dll`
(`libtranscribe` elsewhere), keeping the other files from the archive beside it,
and *Model* at the `.gguf` file.

## Saving transcripts

Turn on **Settings → General → Save transcripts** and every finished line is
appended to `transcripts/omni-YYYY-MM-DD.txt` next to the executable, with the
time of day and the speaker where the provider gives one:

```
=== 2026-09-22 14:03 ===
14:03:17  [1] hey, can you hear me?
14:03:24  [2] yes, you're fine
14:03:31  [1] then let's start
```

A new file per day, in your local time. Plain text, so grep works.

## Settings worth explaining

Most of the settings say what they do. Three do not:

**Threshold** is how loud sound has to be before it counts as speech. Below it,
audio is dropped and never sent anywhere, which saves money on a paid provider
and keeps stale subtitles from lingering. Too high and quiet speech is ignored;
too low and background noise keeps the stream permanently awake. A microphone
usually needs a lower value than system audio.

**Hangover Chunks** is how long the stream stays open after the sound drops
below the threshold, so a pause mid-sentence does not cut the phrase in half.

**Max Blocks** is how many blocks can the current overlay contain. One block is one speaker.

**Max Lines** is how many lines can a single block consist of.

## Building from source

Needs the [Rust toolchain](https://rust-lang.org/tools/install/). Linux also
needs ALSA, XCB and libudev development packages, see the `apt` list in
`.github/workflows/rust.yml` for the exact names.

```commandline
git clone https://github.com/eoftgge/omni_stt.git
cd omni_stt
cargo build --release
```

The binary lands in `target/release/`.

## Licence

MIT, see [LICENSE](LICENSE). Bundled fonts and dependencies have their own
terms, listed in [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).

## Problems

Open an [issue](https://github.com/eoftgge/omni_stt/issues). Attaching
`logs/omni.log` (turn on **Settings → App → Log to file** first) saves a
round of questions. If the app closed by itself or did not start, attach
`logs/crash.log` too.

## Support

If Omni-STT is useful to you and you'd like to support its development:

| Coin | Network | Address |
|---|---|---|
| USDC, USDT or SOL | Solana | `9yjnQRWAEifMnZHSNQKcr1Drwzw8H9on3cZXien4duQ` |
| BTC | Bitcoin | `bc1qzdq6pdxzwu9tyqepkgdx0k0tndape9ww3rynr2` |

Please double-check the network before sending: coins sent on the wrong
network are lost. Copy the address from this page, not from your transaction
history.
