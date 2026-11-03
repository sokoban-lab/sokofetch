# sokofetch

> [!WARNING]  
> None of the sites invites a crawler — each one's `robots.txt` says so in its own way, and the
> table below says how. Keep fetches one-off, low-volume and personal-use, and do not
> redistribute the levels; the copyright belongs to their authors.

A CLI tool for fetching levels from Sokoban websites and exporting them as an [XSB] level
collection.

## Supported sites

- [Sokoban Online](https://www.sokobanonline.com).
- [Let's Logic](https://www.letslogic.com).
- [game-sokoban.com](https://game-sokoban.com).

## Usage

```sh
# Any supported site, by page URL
sokofetch fetch <url>
```

## AI Disclosure

This project is developed entirely with LLM assistance. Reliability is verified by unit
tests only, without human code review.

## License

Licensed under either of

- [Apache License, Version 2.0](LICENSE-APACHE)
- [MIT license](LICENSE-MIT)

at your option.

[XSB]: https://sokobano.de/wiki/index.php?title=Level_format
