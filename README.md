# Omni-STT

Live subtitles for anything your computer plays or your microphone hears.

![Omni-STT running over a video](.github/screenshot.jpg)

The subtitles sit on top of everything and let clicks through, so they stay out
of the way of a film, a game or a call. Good for bad audio, noisy rooms, fast
speakers, and for anyone who would rather read than listen.

## Getting started

1. Download a build from [Releases](https://github.com/eoftgge/omni_stt/releases)
   and run it. There is no installer.
2. In **Speech**, pick an engine (see below).
3. In **Sources**, tick what to listen to: single applications, speakers or a
   microphone. If you touch nothing, it listens to everything your computer plays.
4. Press **Save & Start**. To change something or quit, use the tray icon.

Some antivirus programs complain, because a see-through window on top of
everything is also a malware trick. You can always
[build it yourself](#building).

## Which engine?

| | Soniox | Voxtral | Vosk |
|---|---|---|---|
| Runs | in the cloud | on your graphics card | on your processor |
| Accuracy | best | close to Soniox | noticeably lower |
| Languages | many | 13, detected by itself | one per model, 34 to choose from |
| Tells speakers apart, translates | yes | no | no |
| Needs | an API key, paid | about 4.5 GB of video memory | a 50 MB to 2 GB download |

**Soniox** is the easiest: paste a key from [soniox.com](https://soniox.com) and
go. Your audio is sent to their servers. The key is kept in the system keychain
unless you choose otherwise.

**Voxtral** and **Vosk** work offline, and nothing leaves your computer. Press
**Download** in the settings and the app fetches everything it needs. Voxtral is
new, and integrated graphics will probably be too slow for it.

<details>
<summary>Setting up Voxtral or Vosk by hand</summary>

**Voxtral**: get [transcribe.cpp 0.6.0](https://github.com/handy-computer/transcribe.cpp/releases/tag/v0.6.0)
(the `cpu-vulkan` archive, or `metal` on macOS; other versions will not work) and
a [model](https://huggingface.co/handy-computer/Voxtral-Mini-4B-Realtime-2602-gguf),
`Q4_K_M` is enough.

**Vosk**: get [libvosk](https://github.com/alphacep/vosk-api/releases) and a
[model](https://alphacephei.com/vosk/models).

Unpack them and point *Library* and *Model* at the result. Keep the files from the
library archive together, it will not load without its neighbours.

</details>

## Tips

- **Games and music in the background:** on Windows, tick just the application you
  want, such as Discord. Nothing else gets into the subtitles. It does not have to
  be running yet. This needs Windows 11 or a recent Windows 10.
- **Calls:** tick your microphone as well to get both sides. Wear headphones, or the
  microphone will hear the others too and you will see everything twice.
- **Transcripts:** turn on **App → Save transcripts** to keep everything as text, one
  file a day in the `transcripts` folder.
- **Linux:** to capture system audio, pick the monitor source listed under
  Microphone.
- **macOS:** capturing system audio needs a virtual device such as BlackHole. Nobody
  has tested this yet.

## Building

You need [Rust](https://rust-lang.org/tools/install/). On Linux, also install the
packages listed in [rust.yml](.github/workflows/rust.yml).

```
git clone https://github.com/eoftgge/omni_stt.git
cd omni_stt
cargo build --release
```

## Something broke?

Open an [issue](https://github.com/eoftgge/omni_stt/issues). It helps a lot to
attach the log: turn on **App → Log to file** and repeat the problem. If the app
crashed, attach `logs/crash.log` as well.

## Support

If you like Omni-STT, you can help its development:

| Coin | Network | Address |
|---|---|---|
| USDC, USDT or SOL | Solana | `9yjnQRWAEifMnZHSNQKcr1Drwzw8H9on3cZXien4duQ` |
| BTC | Bitcoin | `bc1qzdq6pdxzwu9tyqepkgdx0k0tndape9ww3rynr2` |

Please check the network before sending, coins sent to the wrong one are lost.

## Licence

[MIT](LICENSE). Fonts and libraries have their own licences, listed in
[THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).
