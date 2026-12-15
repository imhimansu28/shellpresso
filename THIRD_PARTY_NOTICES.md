# Third-party notices

The native adapter in src/terminal.rs is adapted from gpui-libghostty 0.3.1 by behzade, https://github.com/behzade/gpui-libghostty (MIT). Local changes add app configuration, text insertion and file drops.

The gpui-libghostty dependency vendors Ghostty (MIT) and its build dependencies; their licenses are retained in the Cargo registry source archive. GPUI is Apache-2.0.

## gpui-libghostty adapter

MIT License

Copyright (c) 2026 Behzad Ehsani

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

## Ghostty zsh integration

The unmodified `vendor/gpui-libghostty/vendor/ghostty/src/shell-integration/zsh/ghostty-integration`
script is based on Kitty's integration and licensed under **GPL-3.0-or-later**, not
MIT. Its original copyright/license header is retained. It is not compiled into the
`shellpresso` binary; a standalone source copy is shipped in the app bundle's
`Contents/Resources/ghostty/shell-integration/zsh/` directory and read from disk at
runtime into each session's private temporary directory for `zsh` to source.
The full GPL v3 license is included alongside this notice as `GPL-3.0.txt`.

## GPUI

`vendor/gpui-pre` contains gpui-pre 0.3.4, based on GPUI by Zed Industries,
licensed under Apache-2.0. The original license is retained there and bundled
as `GPUI-LICENSE-APACHE`. Local event-handling changes are described in
`vendor/PATCHES.md`.

## Spotify branding assets

The unmodified SVGs in `assets/spotify/` are Spotify's official green logo
and icon assets, downloaded from the Design & Branding Guidelines on October 23,
2026. They are Spotify trademarks and are not covered by this project's MIT
license. Their use is limited to attribution of the optional Spotify integration;
shellpresso is not endorsed by Spotify.

Source: https://developer.spotify.com/documentation/design
Archives: https://developer.spotify.com/images/guidelines/design/2024-spotify-full-logo.zip
and https://developer.spotify.com/images/guidelines/design/2024-spotify-logo-icon.zip

## fzf-tab (optional shell completion)

`vendor/fzf-tab` contains the unmodified shell runtime from Aloxaf/fzf-tab,
https://github.com/Aloxaf/fzf-tab, pinned at commit
`24105b15714bfec37989ed5c5b6e60f572253019`. The optional native module is omitted.
The app embeds these sources and extracts them only for opted-in sessions. Our
separate loader keeps completion scratch files inside the private session directory.
The `fzf` executable is not bundled; the user's existing installation is used.

MIT License

Copyright (c) 2019-2026 Aloxaf

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

### Bundled zsh-ls-colors

MIT License

Copyright (c) 2019 Gamma

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

## Coffee Minimal configuration

The session-only profile in `assets/shell/coffee-minimal.zsh` follows Powerlevel10k's
Lean configuration conventions (https://github.com/romkatv/powerlevel10k).
The Powerlevel10k engine is not bundled; the user's existing installation is used.

Copyright (c) 2009-2014 Robby Russell and contributors (see https://github.com/robbyrussell/oh-my-zsh/contributors)
Copyright (c) 2014-2017 Ben Hilburn <bhilburn@gmail.com>
Copyright (c) 2019 Roman Perepelitsa <roman.perepelitsa@gmail.com> and contributors (see https://github.com/romkatv/powerlevel10k/contributors)

MIT LICENSE

Permission is hereby granted, free of charge, to any person obtaining a copy of
this software and associated documentation files (the "Software"), to deal in
the Software without restriction, including without limitation the rights to
use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of
the Software, and to permit persons to whom the Software is furnished to do so,
subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS
FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR
COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER
IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN
CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
