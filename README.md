# klistra

Clipboard history for Linux. Meta+V, find it, Enter: pasted where you were.

![klistra](docs/images/hero.png)

- Opens in 30 ms. The background service uses 8 MB and no CPU.
- Searches 100 000 clips in 2 ms, including the text in screenshots.
- Enter pastes into the app you came from.
- Passwords and API keys are never written to disk.
- KDE Plasma, GNOME, Sway, Hyprland, X11.
- Nothing leaves your computer.

## Paste as

![Paste as](docs/images/paste-as.png)

Shift+Enter: UPPERCASE, snake_case, camelCase, indented JSON, one line, or your own regex rules.
With a preview.

## Text in images

![Search finds a screenshot](docs/images/search.png)

Copied screenshots are read with OCR (120+ languages). Search finds them; paste the image or its
text.

## Several at once

![Four clips picked](docs/images/pick-several.png)

Ctrl+click or Shift+↑/↓, then Enter pastes them in order.

## Emoji, GIFs, symbols

![Emoji tab](docs/images/emoji.png)

Emoji search in 22 languages, GIFs from Klipy or GIPHY, symbols, kaomoji. Each tab can be turned off.

## Secrets

Password managers, token patterns (GitHub, AWS, OpenAI, JWT, private keys…) and screenshots of
them: kept in memory only, masked, gone after 10 minutes.

## Themes

![Themes](docs/images/themes.png)

Seven themes, light and dark, your accent, font and row density.

## Install

```sh
./packaging/install.sh
sudo ./packaging/install.sh --permissions   # once, so it can paste for you
```

Press Meta+V. A one-minute guide shows the rest.

| Key | Does |
| --- | --- |
| Enter | paste |
| Shift+Enter | paste as |

Developers: [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md)
