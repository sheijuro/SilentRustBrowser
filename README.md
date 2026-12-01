<div align="center">
  <img src="assets/silent.png" width="88" alt="Логотип Silent">
  <h1>Silent</h1>
  <p><strong>Быстрый минималистичный браузер для Windows. Больше места для сайта.</strong><br>
  Лёгкая оболочка без визуального шума и собственной телеметрии.</p>
  <p>
    <img src="https://img.shields.io/badge/v1.1.0-242424" alt="v1.1.1">
    <img src="https://img.shields.io/badge/Rust-242424?logo=rust" alt="Rust">
    <img src="https://img.shields.io/badge/WebView2-242424" alt="WebView2">
    <img src="https://img.shields.io/badge/Windows_10%2F11-x64-242424" alt="Windows 10/11 x64">
    <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-242424" alt="MIT License"></a>
  </p>
  <p>
    <a href="https://github.com/sheijuro/SilentRustBrowser/releases/latest/download/SilentSetup.exe"><img src="https://img.shields.io/badge/Скачать_установщик-SilentSetup.exe-285841?style=for-the-badge" alt="Скачать SilentSetup.exe (установщик)"></a>
    <a href="https://github.com/sheijuro/SilentRustBrowser/releases/latest/download/silent.exe"><img src="https://img.shields.io/badge/Скачать_Portable-silent.exe-363640?style=for-the-badge" alt="Скачать Portable (silent.exe)"></a>
    <a href="https://github.com/sheijuro/SilentRustBrowser/releases"><img src="https://img.shields.io/badge/Все_релизы-363640?style=for-the-badge" alt="Все релизы"></a>
  </p>
</div>

| OLED-тема | Светлая тема |
| :---: | :---: |
| [![Новая вкладка Silent в OLED-теме](docs/dark.png)](docs/dark.png) | [![Новая вкладка Silent в светлой теме](docs/light.png)](docs/light.png) |

## Что нового в v1.1.0

- **Вкладку можно вынести в отдельное окно.** Потяните её вниз за пределы панели, удерживая левую кнопку мыши. Окно последует за курсором, а страница сохранит своё состояние. Все окна работают в одном процессе Silent.
- **Вкладку можно вернуть на место.** Подведите её к панели другого окна и отпустите. Тонкий маркер между вкладками покажет место вставки даже при разном масштабе окон.
- **Последнюю вкладку можно закрыть и продолжить работу.** В окне останется стартовый экран с поиском. Введите запрос, откройте закладку или нажмите «+», чтобы создать первую вкладку.

## Почему Silent?

- **Для тёмной комнаты и светлого дня.** Чистый чёрный фон для OLED или светлая тема в один клик. Вкладки, адресная строка и закладки всегда под рукой.
- **Около 50 МиБ на оболочку.** Интерфейс написан на Rust и рисуется через Direct3D 11. Память открытых сайтов зависит от их содержимого и учитывается отдельно.
- **Оставьте вкладку на потом.** Нажмите луну, чтобы усыпить фоновые вкладки. Авто-сон включается через четыре минуты бездействия и пропускает вкладки со звуком. Чтобы продолжить, выберите вкладку.
- **Меньше рекламы.** Встроенный AdBlock скрывает рекламные блоки и блокирует распространённые трекеры.
- **Пароли остаются на компьютере.** Импортируйте их из CSV в локальный менеджер. Windows DPAPI защищает сохранённые пароли с привязкой к вашей учётной записи Windows.
- **Знакомые закладки с первого дня.** Выберите Chrome, Edge, Brave, Яндекс Браузер или Firefox и нажмите «Синхронизировать». Silent добавит новые адреса без дублей.

## Безопасность и приватность

Silent не собирает собственную телеметрию. Поисковик получает отправленный запрос, а при загрузке значков через внешние сервисы Google или DuckDuckGo сервис получает имя сайта. У посещаемых сайтов и Microsoft WebView2 свои правила обработки данных.

Страницы работают в песочнице WebView2. Обновляйте WebView2 Runtime вместе с Windows. Менеджер Silent шифрует пароли через Windows DPAPI для текущей учётной записи. Домены и логины доступны для поиска. Исходный CSV после импорта и пароль, скопированный в буфер обмена, требуют отдельной защиты.

Исходный код открыт. GitHub Actions собирает релиз по тегу с зафиксированными в Cargo.lock версиями библиотек. Рецепт сборки можно повторить, но образ Windows и версия компилятора могут меняться. Для проверки скачанного файла сравните его SHA-256 с SHA256SUMS.txt того же релиза. [Сборка релиза](.github/workflows/release.yml) · [Сообщить об уязвимости](SECURITY.md)

## Установка

| Вариант | Когда выбрать |
| --- | --- |
| [**Установщик** · SilentSetup.exe](https://github.com/sheijuro/SilentRustBrowser/releases/latest/download/SilentSetup.exe) | Для повседневной работы. Устанавливается без прав администратора, добавляет ярлык в «Пуск» и позволяет выбрать Silent браузером по умолчанию. |
| [**Portable** · silent.exe](https://github.com/sheijuro/SilentRustBrowser/releases/latest/download/silent.exe) | Чтобы попробовать Silent сразу. Сохраните файл в удобную папку и откройте. Профиль и настройки сохраняются в `%LOCALAPPDATA%\Silent`. |

Для обоих вариантов нужны **Windows 10/11 x64** и **Microsoft Edge WebView2 Evergreen Runtime**. [Скачать WebView2 у Microsoft](https://developer.microsoft.com/microsoft-edge/webview2/)

> [!NOTE]
> У Silent нет коммерческой подписи кода, поэтому Windows SmartScreen может показать предупреждение. Для проверки скачайте `SHA256SUMS.txt` из того же релиза и сравните строку для вашего файла с выводом `Get-FileHash .\SilentSetup.exe -Algorithm SHA256` (для Portable укажите `.\silent.exe`).

<details>
<summary>Сборка из исходников (для разработчиков)</summary>

Понадобятся Rust stable, Visual Studio Build Tools с C++, Windows SDK и Inno Setup 6. В корне проекта выполните:

```powershell
rustup toolchain install stable-x86_64-pc-windows-msvc
cargo +stable-x86_64-pc-windows-msvc check --locked
cargo +stable-x86_64-pc-windows-msvc test --locked
cargo +stable-x86_64-pc-windows-msvc build --release --locked
iscc /DAppVersion=1.1.0 installer/SilentSetup.iss
```

Браузер появится в `target/release/silent.exe`, установщик — в `installer/SilentSetup.exe`.

</details>

## Лицензия

[MIT](LICENSE) © 2026 sheijuro. [Лицензии рендерера egui-directx11](vendor/egui-directx11/).
