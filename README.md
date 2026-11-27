<div align="center">
  <img src="assets/silent.png" width="88" alt="Логотип Silent">
  <h1>Silent</h1>
  <p>Браузер для Windows с нативной оболочкой на Rust и движком Microsoft Edge WebView2.</p>
  <a href="https://github.com/sheijuro/Silent/releases/tag/v1.0.0"><img alt="v1.0.0" src="https://img.shields.io/badge/v1.0.0-242424"></a>
  <img alt="Rust" src="https://img.shields.io/badge/Rust-242424?logo=rust">
  <img alt="WebView2" src="https://img.shields.io/badge/WebView2-242424">
  <img alt="Windows x64" src="https://img.shields.io/badge/Windows-x64-242424">
  <a href="LICENSE"><img alt="MIT License" src="https://img.shields.io/badge/License-MIT-242424"></a>
</div>

## Интерфейс

| Тёмная OLED | Светлая |
| :---: | :---: |
| [![Тёмная тема Silent](docs/dark.png)](docs/dark.png) | [![Светлая тема Silent](docs/light.png)](docs/light.png) |

## Возможности

- Нативная оболочка egui на Direct3D 11. Ориентир для самого процесса Silent с одной лёгкой страницей — около 50 МиБ физической памяти. Процессы сайтов учитываются отдельно.
- Кнопка луны приостанавливает фоновые вкладки через WebView2 TrySuspend. После четырёх минут бездействия Silent также усыпляет вкладки автоматически, пропуская вкладки с воспроизведением звука. Выбор вкладки возобновляет её работу.
- Встроенный AdBlock, панель закладок с цветными иконками и поиск по странице.
- Импорт новых закладок из Chrome, Edge, Brave, Яндекс Браузера и Firefox вручную или при запуске. Доступны импорт и экспорт HTML.
- Локальный менеджер паролей с ручным добавлением и импортом CSV. Пароли защищены Windows DPAPI для текущего пользователя. Автосохранением паролей сайтов отдельно управляет WebView2.

## Установка

Скачайте **SilentSetup.exe** со страницы релизов и запустите установку для текущего пользователя. Для запуска без установки выберите **silent.exe**. Требуются Windows 10/11 x64 и Microsoft Edge WebView2 Evergreen Runtime. [Релизы Silent](https://github.com/sheijuro/Silent/releases) · [Скачать WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/)

> [!NOTE]
> У проекта нет коммерческого сертификата подписи кода. GitHub Actions выпускает неподписанные файлы, поэтому Windows SmartScreen может показать предупреждение. Для проверки целостности скачайте SHA256SUMS.txt из того же релиза и сравните хеш установщика со строкой для SilentSetup.exe. Контрольная сумма подтверждает совпадение с опубликованным файлом.

```powershell
Get-FileHash .\SilentSetup.exe -Algorithm SHA256
```

## Сборка из исходников

Установите Rust stable для MSVC, Visual Studio Build Tools с поддержкой C++, Windows SDK и Inno Setup 6. Выполните в корне проекта:

```powershell
rustup default stable-x86_64-pc-windows-msvc
cargo check --locked
cargo test --locked
cargo build --release --locked
iscc /DAppVersion=1.0.0 installer/SilentSetup.iss
```

Браузер появится в `target/release/silent.exe`, установщик — в `installer/SilentSetup.exe`. При пуше тега `v1.0.0` GitHub Actions сверяет тег с версией бинарника и публикует оба файла и SHA256SUMS.txt.

## Лицензия

[MIT](LICENSE) © 2026 sheijuro. Адаптированный рендерер egui-directx11 распространяется с [лицензиями оригинального проекта](vendor/egui-directx11/).
