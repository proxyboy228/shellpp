//! Language belongs to the UI thread. Only static interface strings pass
//! through this catalogue. Never translate user data or command output.
use std::cell::Cell;

thread_local! {
    static CURRENT: Cell<(&'static str, bool)> = const { Cell::new(("en",false)) };
}
pub(crate) fn apply(value: &str, cx: &mut gpui::App) {
    let choice = match value {
        "ru" => ("ru", true),
        "system" => (
            "system",
            sys_locale::get_locale()
                .is_some_and(|locale| locale.split(['-', '_']).next() == Some("ru")),
        ),
        _ => ("en", false),
    };
    if CURRENT.replace(choice) != choice {
        #[cfg(target_os = "macos")]
        crate::shell::macos::refresh_menu(cx);
        cx.refresh_windows();
    }
}
pub(crate) fn selected() -> &'static str {
    CURRENT.get().0
}
pub(crate) fn tr(en: &'static str, ru: &'static str) -> &'static str {
    if CURRENT.get().1 { ru } else { en }
}
pub(crate) fn russian_ui() -> bool {
    CURRENT.get().1
}

pub(crate) fn counted(n: usize, forms: [&'static str; 3]) -> String {
    let form = match (n % 100, n % 10) {
        (11..=14, _) => forms[2],
        (_, 1) => forms[0],
        (_, 2..=4) => forms[1],
        _ => forms[2],
    };
    format!("{n} {form}")
}

pub(crate) fn label(en: &'static str) -> &'static str {
    if !CURRENT.get().1 {
        return en;
    }
    russian(en)
}

fn russian(en: &str) -> &str {
    match en {
        "Language" => "Язык",
        "System" => "Системный",
        "Light" => "Светлая",
        "Dark" => "Тёмная",
        "Do not save" => "Не сохранять",
        "Offer restore" => "Предлагать восстановление",
        "Reconnect automatically" => "Подключаться автоматически",
        "Standard" => "Обычный",
        "Compact" => "Компактный",
        "Comfortable" => "Просторный",
        "Smaller" => "Меньше",
        "Larger" => "Больше",
        "Reset appearance and restore preferences" => "Сбросить вид и настройки восстановления",
        "Vaults" => "Хранилища",
        "Vault" => "Хранилище",
        "Personal" => "Личное",
        "Personal Vault" => "Личное хранилище",
        "Keyboard shortcuts" => "Горячие клавиши",
        "Settings" => "Настройки",
        "Command palette" => "Палитра команд",
        "New SSH connection" => "Новое подключение SSH",
        "Open local terminal" => "Открыть локальный терминал",
        "Open SFTP" => "Открыть SFTP",
        "Find hosts and tabs" => "Поиск хостов и вкладок",
        "Lock application" => "Заблокировать приложение",
        "Previous active tab" => "Последняя активная вкладка",
        "Reopen closed tab" => "Вернуть закрытую вкладку",
        "Move tab left" => "Вкладку влево",
        "Move tab right" => "Вкладку вправо",
        "Move left" => "Влево",
        "Move right" => "Вправо",
        "Previous tab" => "Предыдущая вкладка",
        "Next tab" => "Следующая вкладка",
        "Go to Vaults" => "Перейти к хранилищам",
        "Go to SFTP" => "Перейти к SFTP",
        "Go to tab 3" => "Перейти к вкладке 3",
        "Go to tab 4" => "Перейти к вкладке 4",
        "Go to tab 5" => "Перейти к вкладке 5",
        "Go to tab 6" => "Перейти к вкладке 6",
        "Go to tab 7" => "Перейти к вкладке 7",
        "Go to tab 8" => "Перейти к вкладке 8",
        "Go to tab 9" => "Перейти к вкладке 9",
        "New local terminal" => "Новый локальный терминал",
        "Lock the app" => "Заблокировать приложение",
        "New serial connection" => "Открыть COM-порт",
        "Close tab or pane" => "Закрыть вкладку или панель",
        "Search hosts and tabs" => "Поиск по хостам и вкладкам",
        "Zoom in" => "Увеличить масштаб",
        "Zoom out" => "Уменьшить масштаб",
        "Reset to 100%" => "Сбросить до 100%",
        "Actual size" => "Исходный масштаб",
        "Open the Hosts screen" => "Открыть список хостов",
        "Split to the right" => "Разделить вправо",
        "Pane on the left" => "Панель слева",
        "Pane on the right" => "Панель справа",
        "Pane above" => "Панель сверху",
        "Pane below" => "Панель снизу",
        "Search in the terminal" => "Поиск в терминале",
        "Broadcast input on or off" => "Включить или выключить групповой ввод",
        "Pin or unpin tab" => "Закрепить или открепить",
        "Rename tab" => "Переименовать вкладку",
        "Duplicate session" => "Дублировать сеанс",
        "Split right" => "Разделить вправо",
        "Split down" => "Разделить вниз",
        "Toggle broadcast input" => "Групповой ввод",
        "Port forwarding" => "Проброс портов",
        "Port Forwarding" => "Проброс портов",
        "Keychain" => "Связка ключей",
        "Snippets" => "Сниппеты",
        "Known Hosts" => "Известные хосты",
        "Known hosts" => "Известные хосты",
        "Logs" => "Журналы",
        "Recently deleted" => "Недавно удалённые",
        "Hosts" => "Хосты",
        "Account & Sync" => "Аккаунт и синхронизация",
        "Security" => "Безопасность",
        "Appearance" => "Оформление",
        "Terminal" => "Терминал",
        "Shortcuts" => "Сочетания клавиш",
        "Updates" => "Обновления",
        "Auto-lock" => "Автоблокировка",
        "Remember on this device" => "Запомнить на этом устройстве",
        "Interface theme" => "Тема интерфейса",
        "Interface size" => "Масштаб интерфейса",
        "Host list" => "Список хостов",
        "Workspace after unlock" => "После разблокировки",
        "Animations" => "Анимация",
        "Off" => "Выкл.",
        "On" => "Вкл.",
        "New Local Terminal" => "Новый локальный терминал",
        "New Serial Connection" => "Новое последовательное подключение",
        "New RDP Connection" => "Новое подключение по RDP",
        "Import Data…" => "Импорт данных…",
        "Export Data…" => "Экспорт данных…",
        "Edit" => "Изменить",
        "Undo" => "Отменить действие",
        "Redo" => "Повторить действие",
        "Cut" => "Вырезать",
        "Copy" => "Копировать",
        "Paste" => "Вставить",
        "Select All" => "Выделить всё",
        "View" => "Вид",
        "Zoom In" => "Увеличить",
        "Zoom Out" => "Уменьшить",
        "Actual Size" => "Исходный размер",
        "Toggle Full Screen" => "Полноэкранный режим",
        "Show or Hide Sidebar" => "Боковая панель",
        "Interface zoom" => "Масштаб интерфейса",
        "Window" => "Окно",
        "Help" => "Справка",
        "Lock" => "Заблокировать",
        "Exit" => "Выйти",
        "New Window" => "Новое окно",
        "New tab" => "Новая вкладка",
        "Close tab" => "Закрыть вкладку",
        "Notifications" => "Уведомления",
        "Terminal sidebar" => "Панель терминала",
        "Duplicate" => "Дублировать",
        "Duplicate in a New Window" => "Дублировать в новом окне",
        "Rename" => "Переименовать",
        "Split Horizontally" => "Разделить по горизонтали",
        "Split Vertically" => "Разделить по вертикали",
        "Broadcast Input" => "Групповой ввод",
        "Stop Broadcast Input" => "Остановить групповой ввод",
        "Close" => "Закрыть",
        "Close Window" => "Закрыть окно",
        "Cancel" => "Отмена",
        "Save" => "Сохранить",
        "Apply" => "Применить",
        "Create" => "Создать",
        "Remove" => "Удалить",
        "Delete" => "Удалить",
        "Add" => "Добавить",
        "Done" => "Готово",
        "Continue" => "Продолжить",
        "Back" => "Назад",
        "Next" => "Далее",
        "Name" => "Имя",
        "Password" => "Пароль",
        "Unlock" => "Разблокировать",
        "Connect" => "Подключиться",
        "Disconnect" => "Отключиться",
        "Reconnect" => "Переподключиться",
        "Search" => "Поиск",
        "Search hosts and tabs, or type user@hostname" => {
            "Поиск хостов и вкладок или user@hostname"
        }
        "Recent connections" => "Недавние подключения",
        "Open tabs" => "Открытые вкладки",
        "Restore" => "Восстановить",
        "Workspaces" => "Рабочие пространства",
        "Create workspace" => "Создать рабочее пространство",
        "Tools" => "Инструменты",
        "History" => "История",
        "Local terminal" => "Локальный терминал",
        "Graphite" => "Графитовый",
        "Jade" => "Нефритовый",
        "Amber" => "Янтарный",
        "Coral" => "Коралловый",
        "Plum" => "Сливовый",
        "Moss" => "Зелёный",
        "Ocean" => "Синий",
        "Rose" => "Розовый",
        "Pin tab" => "Закрепить вкладку",
        "Unpin tab" => "Открепить вкладку",
        "Mark in amber" => "Янтарная метка",
        "Remove mark" => "Снять метку",
        "Close other tabs" => "Закрыть другие вкладки",
        "Close tabs to the right" => "Закрыть вкладки справа",
        "Match case" => "Учитывать регистр",
        "Whole word" => "Целое слово",
        "Regular expression" => "Регулярное выражение",
        "Search in selection" => "Искать в выделенном",
        "Automatic restore starts terminals after the first unlock. RDP tabs wait for you to connect. Do not save clears the previous session." => {
            "После первой разблокировки терминалы запустятся автоматически. Во вкладках RDP подключение запускаете вы. Режим «Не сохранять» удаляет предыдущую раскладку."
        }
        // Additional desktop translations
        "Your data is stored on this device, encrypted." => {
            "Данные зашифрованы и хранятся на этом устройстве."
        }
        "Master password" => "Мастер-пароль",
        "Repeat password" => "Повторите пароль",
        "If you forget the master password, your data cannot be recovered." => {
            "Если вы забудете мастер-пароль, восстановить данные будет невозможно."
        }
        "The key is kept in the system keychain, so Shell++ opens without the password. Any program running as your user can then open your data." => {
            "Ключ сохранится в системной связке ключей. Shell++ будет открываться без пароля. Любая программа, запущенная от вашего имени, сможет получить доступ к данным."
        }
        "Create vault" => "Создать хранилище",
        "At least 8 characters" => "Не менее 8 символов",
        "Passwords do not match" => "Пароли не совпадают",
        "Weak" => "Низкая",
        "Fair" => "Средняя",
        "Good" => "Хорошая",
        "Strong" => "Высокая",
        "Enter the master password to unlock." => "Введите мастер-пароль для разблокировки.",
        "Wrong password" => "Неверный пароль",
        "Forgot password?" => "Забыли пароль?",
        "Please wait…" => "Подождите…",
        "Something went wrong. Try again." => "Произошла ошибка. Попробуйте ещё раз.",
        "Forgot your master password?" => "Забыли мастер-пароль?",
        "The master password cannot be recovered: it is not stored anywhere, and without it nobody can decrypt your data." => {
            "Мастер-пароль нигде не хранится. Восстановить его невозможно, а без него никто не сможет расшифровать ваши данные."
        }
        "This device remembers your vault: restart Shell++ to open it without the password." => {
            "Устройство помнит ваше хранилище. Перезапустите Shell++, чтобы открыть его без пароля."
        }
        "Restore from sync" => "Восстановить через синхронизацию",
        "Sync is not set up on this device." => "Синхронизация на этом устройстве не настроена.",
        "Start with a new vault" => "Создать новое хранилище",
        "Creates an empty vault. The current data file is renamed and kept, not deleted." => {
            "Создаст пустое хранилище. Текущий файл данных сохранится под другим именем."
        }
        "Start with a new vault?" => "Создать новое хранилище?",
        "Your current data is not deleted: the data file is renamed and kept next to the new one, but only the forgotten password opens it. Shell++ starts with an empty vault." => {
            "Текущий файл данных сохранится под другим именем рядом с новым. Чтобы открыть его, понадобится забытый пароль. Shell++ запустится с пустым хранилищем."
        }
        "Team" => "Команда",
        "Check for updates automatically" => "Проверять обновления автоматически",
        "Check once a day without sending identifiers. You choose when to download and install updates." => {
            "Проверка раз в сутки без отправки идентификаторов. Вы сами выбираете, когда скачать и установить обновление."
        }
        "Update source" => "Источник обновлений",
        "Use the default source or an HTTPS link to latest.json. This setting can be exported. Never enter secrets." => {
            "Оставьте источник по умолчанию или укажите HTTPS-ссылку на latest.json. Адрес попадает в экспорт настроек. Не указывайте пароли и токены."
        }
        "Enter an HTTPS address with a file name" => "Укажите HTTPS-адрес файла обновлений",
        "Reset to Default" => "По умолчанию",
        "Check Now" => "Проверить",
        "Sync server" => "Сервер синхронизации",
        "Shell++ works without an account. Connect a sync server you run yourself to keep this vault in sync across your devices." => {
            "Shell++ работает без аккаунта. Подключите собственный сервер, чтобы синхронизировать хранилище между устройствами."
        }
        "Connect sync server" => "Подключить сервер",
        "Your data" => "Ваши данные",
        "Export everything to a file, or bring a file back." => {
            "Экспортируйте все данные в файл или восстановите их из файла."
        }
        "Export Data..." => "Экспорт данных…",
        "Import Data..." => "Импорт данных…",
        "Show hidden files" => "Показывать скрытые файлы",
        "Files and folders whose names start with a dot." => {
            "Файлы и папки, имена которых начинаются с точки."
        }
        "Confirm deletion" => "Подтверждать удаление",
        "Ask before files and folders are deleted." => {
            "Запрашивать подтверждение перед удалением файлов и папок."
        }
        "When a file with the same name exists" => "Если файл с таким именем уже есть",
        "Ask" => "Спрашивать",
        "Replace" => "Заменять",
        "Skip" => "Пропускать",
        "Transfers at the same time" => "Параллельные передачи",
        "Program for Open" => "Программа для открытия файлов",
        "Empty: the program the system assigns to the file type. Open with always asks." => {
            "Оставьте поле пустым для системного приложения. При выборе «Открыть с помощью» программа запрашивается каждый раз."
        }
        "The system's program" => "Системное приложение",
        "Keep the connection log" => "Срок хранения журнала подключений",
        "Older entries are removed. Saved entries are kept." => {
            "Старые записи удаляются, кроме отмеченных как сохранённые."
        }
        "Record session output" => "Записывать вывод сеансов",
        "Keeps what servers print in each session, encrypted on this device and never synced. A host can decide for itself (its Record output). Output can contain secrets." => {
            "Вывод серверов хранится на этом устройстве в зашифрованном виде без синхронизации. Для каждого хоста можно задать своё правило. В выводе могут быть секреты."
        }
        "Record session output?" => "Записывать вывод сеансов?",
        "Everything the servers print is kept, also passwords, keys and tokens a program prints or a command echoes. Recordings are encrypted on this device, never synced, and go with their log entry." => {
            "Сохраняется весь вывод, включая пароли, ключи и токены, показанные программой или командой. Записи шифруются на этом устройстве, не синхронизируются и удаляются вместе с записью журнала."
        }
        "Record output" => "Записывать вывод",
        "Clear the log" => "Очистить журнал",
        "Set of keys" => "Набор сочетаний",
        "PC" => "ПК",
        "The PC preset uses Ctrl. The Mac preset maps Cmd to Win on Windows. Windows may reserve Win+number. Custom shortcuts stay." => {
            "В наборе ПК используется Ctrl. В Windows клавише Cmd из набора Mac соответствует Win. Сочетания Win+цифра может перехватить система. Ваши сочетания сохранятся."
        }
        "The PC preset uses Ctrl. The Mac preset maps Cmd to Super on Linux. Custom shortcuts stay." => {
            "В наборе ПК используется Ctrl. В Linux клавише Cmd из набора Mac соответствует Super. Ваши сочетания сохранятся."
        }
        "PC uses Ctrl (Ctrl+Shift in the terminal), Mac uses Cmd. Keys you set yourself stay." => {
            "На ПК используется Ctrl (в терминале Ctrl+Shift), на Mac — Cmd. Ваши сочетания сохранятся."
        }
        "App" => "Приложение",
        "Removes every entry of this device, saved ones too." => {
            "Удаляет все записи на этом устройстве, включая сохранённые."
        }
        "Clear the connection log?" => "Очистить журнал подключений?",
        "Every entry of this device is removed, saved ones too." => {
            "Все записи на этом устройстве будут удалены, включая сохранённые."
        }
        "Click the keys of an action, then press the new ones with Ctrl, Alt or an F-key; Esc cancels. While a terminal has the focus, keys without Shift (such as Ctrl+L or Ctrl+K) go to the shell." => {
            "Нажмите на сочетание и введите новое с Ctrl, Alt или функциональной клавишей. Esc отменяет ввод. В терминале сочетания без Shift, например Ctrl+L и Ctrl+K, передаются оболочке."
        }
        "Press keys..." => "Нажмите клавиши…",
        "Unassigned" => "Не назначено",
        "Leave unassigned" => "Не назначать",
        "Back to the default" => "Вернуть исходное",
        "Reset all" => "Сбросить всё",
        "Another action, or the terminal, has the same keys" => {
            "Сочетание уже используется другим действием или терминалом"
        }
        "Lock Shell++ after this time without keyboard or mouse input in its windows." => {
            "Блокировать Shell++, если в его окнах нет ввода с клавиатуры или мыши в течение заданного времени."
        }
        "Never" => "Никогда",
        "Forward the system agent while locked" => "Пробрасывать системный агент при блокировке",
        "While Shell++ is locked, hosts with Agent Forwarding get no signatures. Turned on, hosts with \"Also offer the system agent's keys\" can still ask your system agent to sign while Shell++ is locked." => {
            "При блокировке Shell++ хосты с пробросом агента не получают подписи. Если включить эту настройку, хосты с опцией «Также предлагать ключи системного агента» смогут запрашивать подписи системного агента и при блокировке."
        }
        "The setting was not saved. Try again." => {
            "Не удалось сохранить настройку. Попробуйте ещё раз."
        }
        "Autoreconnect" => "Автоподключение",
        "After a connection drop, try to reconnect after 1, 2, 4, 8, 16 and 32 seconds, then every minute." => {
            "При обрыве повторять подключение через 1, 2, 4, 8, 16 и 32 секунды, затем каждую минуту."
        }
        "Record command history" => "Сохранять историю команд",
        "Keep the commands you run on saved hosts in the History tab, encrypted. Password prompts, full-screen programs and commands that look like secrets are never recorded. A host can override this." => {
            "Команды сохранённых хостов шифруются и доступны на вкладке «История». Ввод паролей, полноэкранные программы и команды, похожие на секреты, не записываются. Для хоста можно задать своё правило."
        }
        "Copy on select" => "Копировать при выделении",
        "Copy text as soon as you select it with the mouse. Right-click always pastes." => {
            "Сразу копировать выделенный мышью текст. Правая кнопка по умолчанию вставляет текст."
        }
        "Bell sound" => "Звуковой сигнал",
        "Play the system sound when a program rings the terminal bell." => {
            "Воспроизводить системный звук по сигналу терминала."
        }
        "Bright colors for bold text" => "Яркие цвета для жирного текста",
        "Show bold text in the bright variant of its color." => {
            "Показывать жирный текст более ярким оттенком его цвета."
        }
        "Keyword highlighting" => "Подсветка ключевых слов",
        "Color errors, warnings, OK, info and debug words, IP and MAC addresses in plain output. Programs' own colors and full-screen programs are left as they are." => {
            "Выделять ошибки, предупреждения, OK, сведения, отладочные сообщения, IP- и MAC-адреса в обычном выводе. Цвета программ и полноэкранный режим сохраняются."
        }
        "Adjust indistinguishable colors" => "Повышать контрастность",
        "When text is hard to tell from its background, make it lighter or darker until it is readable." => {
            "Осветлять или затемнять текст, если он сливается с фоном."
        }
        "Palette only" => "Только палитра",
        "Theme colors only; exact colors set by programs stay as they are" => {
            "Меняются только цвета темы. Точные цвета программ сохраняются."
        }
        "Always" => "Всегда",
        "Also exact colors set by programs" => "Включая точные цвета программ",
        "Script generation (beta)" => "Генерация скриптов (бета)",
        "Writes a snippet's script from a description, with an OpenAI-compatible service you choose. A description is sent only when you press Generate in the snippet form; the script is never run by itself." => {
            "Создаёт скрипт по описанию через выбранный вами сервис с API OpenAI. Описание отправляется только по кнопке «Сгенерировать». Скрипт не запускается автоматически."
        }
        "Address" => "Адрес",
        "Use https://, or http:// on this computer." => {
            "Используйте https:// или локальный адрес с http://."
        }
        "Model" => "Модель",
        "API key" => "Ключ API",
        "Save key" => "Сохранить ключ",
        "Kept in the system's credential store for this address's host, and sent only there. Leave it empty for a local model." => {
            "Ключ хранится в системной связке и отправляется только указанному хосту. Для локальной модели поле можно не заполнять."
        }
        "Fix the address first: the key is kept for its host." => {
            "Сначала исправьте адрес. Ключ привязан к хосту."
        }
        "The key is saved in the system's credential store." => "Ключ сохранён в системной связке.",
        "The saved key is removed." => "Сохранённый ключ удалён.",
        "The system's credential store did not take the key." => {
            "Системная связка ключей не приняла ключ."
        }
        "Autocomplete (beta)" => "Автодополнение (бета)",
        "Suggests the rest of a command from this host's history while you type; Tab or → accepts it. Never at a password prompt or in full-screen programs." => {
            "Подсказывает команды из истории хоста. Нажмите Tab или → для принятия. Не работает при вводе паролей и в полноэкранном режиме."
        }
        "This host's history" => "История этого хоста",
        "Terminal emulation type" => "Тип терминала",
        "The TERM value sent to the server when a session starts." => {
            "Значение TERM передаётся серверу при запуске сеанса."
        }
        "Default" => "По умолчанию",
        "Font" => "Шрифт",
        "Bundled with Shell++" => "В комплекте с Shell++",
        "Search fonts" => "Найти шрифт",
        "Looking for installed monospace fonts..." => "Поиск моноширинных шрифтов…",
        "Text size" => "Размер текста",
        "Line spacing" => "Межстрочный интервал",
        "Terminal theme" => "Тема терминала",
        "Auto follows the interface palette. A host's own theme takes priority." => {
            "«Авто» подбирает цвета под палитру интерфейса. Если у хоста есть своя тема, применяется она."
        }
        "New" => "Создать",
        "How often to send an SSH keepalive, so that a dropped connection is noticed in time. 0 turns keepalive off. A host can set its own interval." => {
            "Интервал проверок SSH-соединения для обнаружения обрывов. Значение 0 отключает проверки. Для хоста можно задать свой интервал."
        }
        "Interval" => "Интервал",
        "seconds" => "сек.",
        "Categories" => "Категории",
        "The color is shown on dark terminal backgrounds; a lighter or darker shade of it on light ones." => {
            "Основной цвет используется на тёмном фоне, на светлом подбирается другой оттенок."
        }
        "Your rules" => "Ваши правила",
        "A regular expression and its color. Your rules come before the categories; where two match the same text, the first wins." => {
            "Регулярное выражение и цвет подсветки. Правила применяются до категорий. При совпадении действует первое правило."
        }
        "Any case" => "Любой регистр",
        "Add rule" => "Добавить правило",
        "Enter a regular expression that compiles and does not match empty text." => {
            "Введите корректное регулярное выражение, которое не совпадает с пустым текстом."
        }
        "The expression is longer than 512 characters." => "Выражение длиннее 512 символов.",
        "There are 64 rules already. Remove one first." => {
            "Уже есть 64 правила. Сначала удалите одно."
        }
        "The rule could not be saved." => "Не удалось сохранить правило.",
        "Error" => "Ошибка",
        "Warning" => "Предупреждение",
        "Info" => "Сведения",
        "Debug" => "Отладка",
        "IP and MAC addresses" => "IP- и MAC-адреса",
        "Remember on this device was turned off: your vault got a new key, and this device's key was no longer in the system's credential store. Turn it on again to unlock at launch without the password." => {
            "Запоминание на устройстве отключено. Ключ хранилища изменился, а ключ устройства отсутствовал в системной связке. Включите настройку снова для входа без пароля."
        }
        "Export Data" => "Экспорт данных",
        "Shell++ data (JSON): every record and the settings" => {
            "Данные Shell++ (JSON) со всеми записями и настройками"
        }
        "OpenSSH files: an ssh config and the key files" => {
            "Файлы OpenSSH с конфигурацией SSH и ключами"
        }
        "Writes shellpp-ssh-config and the key files into the folder you choose. A key with a passphrase of its own keeps it." => {
            "В выбранную папку будут записаны shellpp-ssh-config и файлы ключей. Собственные парольные фразы ключей сохранятся."
        }
        "Include the key files" => "Включить файлы ключей",
        "Protect the key files with a passphrase" => "Защитить ключи парольной фразой",
        "Passphrase" => "Парольная фраза",
        "Repeat passphrase" => "Повторите парольную фразу",
        "Keys without a passphrase of their own will be written in clear text. Anyone who gets the files can use them." => {
            "Ключи без собственной парольной фразы будут записаны открытым текстом. Любой, кто получит файлы, сможет ими воспользоваться."
        }
        "Some files of the export are already in this folder. Replace them?" => {
            "Некоторые файлы уже есть в папке. Заменить их?"
        }
        "Export" => "Экспорт",
        "Encrypt with a password" => "Зашифровать паролем",
        "Keep the password safe. You’ll need it to open the encrypted file." => {
            "Сохраните пароль в надёжном месте. Он понадобится, чтобы открыть зашифрованный файл."
        }
        "The file will hold your passwords and private keys in clear text. Anyone who gets the file can use them." => {
            "Пароли и закрытые ключи будут записаны открытым текстом. Любой, кто получит файл, сможет ими воспользоваться."
        }
        "I understand" => "Я понимаю риск",
        "Include command history" => "Включить историю команд",
        "Include the connection log" => "Включить журнал подключений",
        "Export…" => "Экспортировать…",
        "Export unencrypted…" => "Экспорт без шифрования…",
        "Exporting…" => "Экспорт…",
        "The data could not be exported." => "Не удалось экспортировать данные.",
        "The file could not be written." => "Не удалось записать файл.",
        "At least 8 characters." => "Не менее 8 символов.",
        "The passwords do not match." => "Пароли не совпадают.",
        "The passphrases do not match." => "Парольные фразы не совпадают.",
        "Import Data" => "Импорт данных",
        "File" => "Файл",
        "Choose file…" => "Выбрать файл…",
        "A Shell++ export (.json or .encrypted.json). Records that are here already are kept; a record changed on both sides is imported as a copy." => {
            "Экспорт Shell++ (.json или .encrypted.json). Текущие записи сохранятся. Если запись изменилась с обеих сторон, будет создана копия."
        }
        "Apply the settings in the file" => "Применить настройки из файла",
        "Full restore from my backup" => "Полностью восстановить из моей резервной копии",
        "Applies every setting of the file, also the commands and programs Shell++ runs. The file may hold a script that will then run on your servers. Use this only for a backup of your own." => {
            "Применяет все настройки файла, включая команды и программы, которые запускает Shell++. Файл может содержать скрипт, который выполнится на ваших серверах. Используйте только свою резервную копию."
        }
        "The file also holds:" => "Дополнительные данные в файле",
        "Import" => "Импорт",
        "Importing…" => "Импорт…",
        "Export password" => "Пароль экспорта",
        "The file is encrypted. Enter the password chosen at export." => {
            "Файл зашифрован. Введите пароль, заданный при экспорте."
        }
        "Choose a file." => "Выберите файл.",
        "The file does not exist." => "Файл не существует.",
        "The file cannot be read." => "Не удалось прочитать файл.",
        "The file is larger than 64 MB." => "Размер файла превышает 64 МБ.",
        "This is not a Shell++ export." => "Это не файл экспорта Shell++.",
        "Wrong password." => "Неверный пароль.",
        "The data could not be imported." => "Не удалось импортировать данные.",
        "Import Finished" => "Импорт завершён",
        "Added" => "Добавлено",
        "Already here" => "Уже было",
        "Imported as copies" => "Импортировано копий",
        "Skipped (history and logs turned off, device data)" => {
            "Пропущено (история и журналы отключены, данные устройства)"
        }
        "Keys kept as unknown (this version cannot read them)" => {
            "Неизвестные ключи (эта версия не может их прочитать)"
        }
        "Commands left out (they look like secrets)" => "Пропущены команды, похожие на секреты",
        "Forwarding rules imported with autostart turned off" => {
            "Правила проброса с отключённым автозапуском"
        }
        "Hosts imported with Agent Forwarding turned off" => "Хосты с отключённым пробросом агента",
        "Errors" => "Ошибки",
        "Settings applied" => "Настройки применены",
        "Settings kept as they are here (programs, scripts, security)" => {
            "Сохранены местные настройки программ, скриптов и безопасности"
        }
        "Connect to a host" => "Подключитесь к хосту",
        "Its files open here, next to the other panel." => "Файлы хоста откроются на этой панели.",
        "Choose host…" => "Выбрать хост…",
        "There are no saved hosts yet." => "Сохранённых хостов пока нет.",
        "Local" => "Локально",
        "Filter" => "Фильтр",
        "Actions" => "Действия",
        "Forward" => "Вперёд",
        "Refresh" => "Обновить",
        "Drives" => "Диски",
        "Local files" => "Локальные файлы",
        "Host…" => "Хост…",
        "Date Modified" => "Дата изменения",
        "Size" => "Размер",
        "Kind" => "Тип",
        "Loading…" => "Загрузка…",
        "This folder is empty." => "Папка пуста.",
        "No file matches the filter." => "Нет файлов, соответствующих фильтру.",
        "Connecting" => "Подключение",
        "Retry" => "Повторить",
        "Open" => "Открыть",
        "Open with…" => "Открыть с помощью…",
        "Copy to target directory" => "Копировать в целевую папку",
        "Rename…" => "Переименовать…",
        "Delete…" => "Удалить…",
        "New Folder…" => "Новая папка…",
        "Edit Permissions…" => "Изменить права…",
        "Show Hidden Files" => "Показывать скрытые файлы",
        "New folder" => "Новая папка",
        "Folder name" => "Имя папки",
        "Use a name without / and other than . and .." => {
            "В имени недопустим знак /. Имена . и .. зарезервированы."
        }
        "Edit permissions" => "Изменить права",
        "Owner" => "Владелец",
        "Group" => "Группа",
        "Others" => "Остальные",
        "Read" => "Чтение",
        "Write" => "Запись",
        "Execute" => "Выполнение",
        "Octal" => "Восьмеричное значение",
        "Apply to everything inside" => "Применить ко всему содержимому",
        "This folder could not be read" => "Не удалось прочитать папку",
        "The folder could not be created" => "Не удалось создать папку",
        "The item could not be renamed" => "Не удалось переименовать",
        "Deleting failed" => "Не удалось удалить",
        "The permissions could not be changed" => "Не удалось изменить права",
        "The file could not be opened" => "Не удалось открыть файл",
        "Uploading the changes failed" => "Не удалось отправить изменения",
        "A copy is open in another program. It is not encrypted; saved changes are uploaded back." => {
            "Копия открыта в другой программе без шифрования. Сохранённые изменения отправляются на сервер."
        }
        "The file changed on the server" => "Файл на сервере изменился",
        "Keep the server's file" => "Оставить версию сервера",
        "Overwrite" => "Перезаписать",
        "Transfers" => "Передачи",
        "Clear finished" => "Убрать завершённые",
        "Pause" => "Пауза",
        "Resume" => "Продолжить",
        "Upload" => "Отправить",
        "Download" => "Скачать",
        "Between hosts" => "Между хостами",
        "Folders cannot be copied between two hosts yet" => {
            "Копирование папок между хостами пока не поддерживается"
        }
        "The host is not connected" => "Нет подключения к хосту",
        "The source and the target are the same file" => {
            "Источник и назначение указывают на один файл"
        }
        "A folder cannot be copied into itself" => "Нельзя скопировать папку в саму себя",
        "An item with this name exists" => "Объект с таким именем уже есть",
        "Open a program file?" => "Открыть исполняемый файл?",
        "Local copy" => "Локальная копия",
        "Queued" => "В очереди",
        "Cancelled" => "Отменено",
        "Paused" => "Приостановлено",
        "A file with this name exists" => "Файл с таким именем уже есть",
        "Keep both" => "Сохранить оба",
        "Apply to all" => "Применить ко всем",
        "In the target folder" => "В целевой папке",
        "Copied" => "Скопировано",
        "New key" => "Новый ключ",
        "More ways to add" => "Другие способы добавления",
        "Generate key" => "Создать ключ",
        "New identity" => "Новый профиль доступа",
        "Certificate" => "Сертификат",
        "Search keys and identities" => "Поиск ключей и профилей доступа",
        "Tiles" => "Плитки",
        "List" => "Список",
        "Sort" => "Сортировка",
        "By name" => "По имени",
        "By creation date" => "По дате создания",
        "By modification date" => "По дате изменения",
        "Keys" => "Ключи",
        "Identities" => "Профили доступа",
        "No keys yet" => "Ключей пока нет",
        "Type" => "Тип",
        "unknown" => "неизвестно",
        "Key" => "Ключ",
        "Password and key" => "Пароль и ключ",
        "No authentication method" => "Нет способа входа",
        "SHA256 fingerprint" => "Отпечаток SHA256",
        "Username" => "Имя пользователя",
        "Authentication" => "Аутентификация",
        "Generate a new key pair, or import a key you already use: OpenSSH, PEM and PuTTY (.ppk) files are read." => {
            "Создайте пару ключей или импортируйте существующий ключ OpenSSH, PEM или PuTTY (.ppk)."
        }
        "Generate" => "Создать",
        "Import from SSH folder" => "Импорт из папки SSH",
        "No keys or identities match the search" => "Ключей и профилей доступа не найдено",
        "Key details" => "Сведения о ключе",
        "Label" => "Метка",
        "Private key" => "Закрытый ключ",
        "Public key" => "Открытый ключ",
        "The private key is hidden." => "Закрытый ключ скрыт.",
        "Show" => "Показать",
        "Hide" => "Скрыть",
        "Copy private key" => "Копировать закрытый ключ",
        "Private key copied. The clipboard is cleared in 30 seconds." => {
            "Закрытый ключ скопирован. Буфер обмена очистится через 30 секунд."
        }
        "The private key could not be copied" => "Не удалось скопировать закрытый ключ",
        "The private key could not be read" => "Не удалось прочитать закрытый ключ",
        "Copy public key" => "Копировать открытый ключ",
        "Public key copied" => "Открытый ключ скопирован",
        "Copy fingerprint" => "Копировать отпечаток",
        "Fingerprint copied" => "Отпечаток скопирован",
        "The public key could not be read from this key." => "Не удалось извлечь открытый ключ.",
        "Not protected by a passphrase" => "Без парольной фразы",
        "Protected by a passphrase, saved in the vault" => "Парольная фраза сохранена в хранилище",
        "Protected by a passphrase, asked on every connection" => {
            "Парольная фраза запрашивается при каждом подключении"
        }
        "This client cannot read this key: its type is not supported or the record is damaged. It is kept as it is." => {
            "Клиент не может прочитать ключ из-за неподдерживаемого типа или повреждения записи. Ключ сохранён без изменений."
        }
        "Key export" => "Экспорт ключа",
        "Adds the public key to ~/.ssh/authorized_keys on the hosts you choose, without duplicates." => {
            "Добавляет открытый ключ в ~/.ssh/authorized_keys на выбранных хостах без дубликатов."
        }
        "Export to host…" => "Экспорт на хост…",
        "Export to host" => "Экспорт на хост",
        "Select all" => "Выбрать всё",
        "Hosts sign in with their saved credentials; a host whose key is not in Known Hosts yet is left as it is." => {
            "Для входа используются сохранённые данные. Хосты, ключей которых ещё нет среди известных, пропускаются."
        }
        "Search hosts" => "Поиск хостов",
        "No saved host matches." => "Нет подходящих хостов.",
        "Already there" => "Уже добавлен",
        "Connect once to save its host key first" => {
            "Сначала подключитесь, чтобы сохранить ключ хоста"
        }
        "No saved credentials signed in" => "Сохранённые данные не подошли",
        "Remove key?" => "Удалить ключ?",
        "No host or identity uses it." => {
            "Этот ключ не используется хостами или профилями доступа."
        }
        "These will lose the key and connect with their other sign-in methods until another key is set:" => {
            "Пока вы не укажете другой ключ, следующие записи будут использовать другие способы входа"
        }
        "Groups" => "Группы",
        "Key removed" => "Ключ удалён",
        "The key could not be removed" => "Не удалось удалить ключ",
        "The key could not be restored" => "Не удалось восстановить ключ",
        "Export to file…" => "Экспорт в файл…",
        "The label could not be saved" => "Не удалось сохранить метку",
        "Key type" => "Тип ключа",
        "Curve" => "Кривая",
        "Key size" => "Размер ключа",
        "3072 bits" => "3072 бита",
        "4096 bits" => "4096 бит",
        "For example, work laptop" => "Например, рабочий ноутбук",
        "Optional" => "Необязательно",
        "The same passphrase again" => "Повторите парольную фразу",
        "Save in the vault" => "Сохранить в хранилище",
        "Ask on every connection" => "Спрашивать при каждом подключении",
        "Generating…" => "Создание…",
        "Generating an RSA key takes a few seconds." => {
            "Создание ключа RSA занимает несколько секунд."
        }
        "The key could not be generated" => "Не удалось создать ключ",
        "Paste a private key, choose a file or drop one here." => {
            "Вставьте закрытый ключ, выберите файл или перетащите его сюда."
        }
        "FIDO2 key" => "Ключ FIDO2",
        "Paste or choose the private key file that ssh-keygen -t ed25519-sk (or ecdsa-sk) made. It holds only a handle: the key stays on the security key." => {
            "Вставьте или выберите файл закрытого ключа, созданный командой ssh-keygen -t ed25519-sk или ecdsa-sk. В нём только ссылка, сам ключ остаётся на устройстве безопасности."
        }
        "Add an OpenSSH user certificate to the key it certifies" => {
            "Добавить пользовательский сертификат OpenSSH к соответствующему ключу"
        }
        "Add a certificate" => "Добавить сертификат",
        "Paste the certificate (the key-cert.pub file) or choose the file. It goes onto the key in the Keychain whose public key it certifies." => {
            "Вставьте сертификат (key-cert.pub) или выберите файл. Сертификат будет добавлен к соответствующему ключу в связке."
        }
        "Key ID" => "ID ключа",
        "Principals" => "Имена пользователей",
        "Any user" => "Любой пользователь",
        "Valid" => "Срок действия",
        "forever" => "бессрочно",
        "CA fingerprint" => "Отпечаток центра сертификации",
        "This certificate has expired: servers refuse it." => {
            "Сертификат истёк. Серверы его отклоняют."
        }
        "This certificate is not valid yet." => "Срок действия сертификата ещё не наступил.",
        "Remove certificate" => "Удалить сертификат",
        "The certificate could not be removed" => "Не удалось удалить сертификат",
        "No key in the Keychain matches this certificate: import its private key first." => {
            "В связке нет соответствующего ключа. Сначала импортируйте закрытый ключ."
        }
        "This is not an OpenSSH user certificate." => "Это не пользовательский сертификат OpenSSH.",
        "Import a key made on a FIDO2 security key. Signing in with it asks you to touch the key (on Windows in the Windows Security dialog)." => {
            "Импорт ключа с устройства FIDO2. Для входа потребуется коснуться устройства (в Windows появится окно безопасности)."
        }
        "Create on the security key" => "Создать на устройстве безопасности",
        "Touch the security key…" => "Коснитесь устройства безопасности…",
        "Cancelled: no key was made." => "Отменено. Ключ не создан.",
        "No security key was found." => "Устройство безопасности не найдено.",
        "The security key made no key." => "Устройство не создало ключ.",
        "Shell++ security key" => "Ключ безопасности Shell++",
        "From the key comment" => "Из комментария к ключу",
        "Format" => "Формат",
        "Checking…" => "Проверка…",
        "Protected by a passphrase: enter it to import the key." => {
            "Введите парольную фразу для импорта ключа."
        }
        "The key could not be imported" => "Не удалось импортировать ключ",
        "This key is already in the Keychain" => "Ключ уже есть в связке",
        "Keys in ~/.ssh" => "Ключи в ~/.ssh",
        "No private keys were found in ~/.ssh." => "В ~/.ssh закрытых ключей нет.",
        "The ~/.ssh folder was not found." => "Папка ~/.ssh не найдена.",
        "The file could not be read." => "Не удалось прочитать файл.",
        "The file is too large for a key." => "Файл слишком большой для ключа.",
        "Connect a sync server" => "Подключить сервер синхронизации",
        "Server address" => "Адрес сервера",
        "Your own Shell++ server, for example sync.example.com. Plain http:// works only for localhost." => {
            "Ваш сервер Shell++, например sync.example.com. Протокол http:// доступен только для localhost."
        }
        "Check the server's certificate" => "Проверьте сертификат сервера",
        "This certificate is not issued by an authority your system trusts. Trust it only if the fingerprint matches your server's certificate (server/README.md shows how to read it)." => {
            "Система не доверяет центру, выдавшему этот сертификат. Доверяйте ему только при совпадении отпечатка с сертификатом вашего сервера. См. инструкции в server/README.md."
        }
        "The server shows another certificate than the one you trusted. Sync is stopped until you confirm the new one; nothing on this device is changed. An unannounced change can mean an attack: if you did not renew the certificate, do not continue." => {
            "Сервер предъявил другой сертификат. Синхронизация приостановлена до подтверждения. Данные устройства не изменились. Неожиданная замена может означать атаку. Если вы не обновляли сертификат, не продолжайте."
        }
        "The server's certificate changed" => "Сертификат сервера изменился",
        "The secure connection to the server failed. Shell++ does not connect to it." => {
            "Не удалось установить защищённое соединение. Shell++ не будет подключаться."
        }
        "Server" => "Сервер",
        "Trusted until now" => "Ранее доверенный",
        "Shown now" => "Текущий",
        "Your system trusts the new certificate." => "Система доверяет новому сертификату.",
        "Your system does not trust the new certificate." => {
            "Система не доверяет новому сертификату."
        }
        "On the server, openssl x509 -noout -fingerprint -sha256 -in <certificate file> prints the fingerprint to compare." => {
            "Для сверки отпечатка выполните на сервере команду openssl x509 -noout -fingerprint -sha256 -in <файл сертификата>."
        }
        "Trust the new certificate" => "Доверять новому сертификату",
        "Use the system's trust" => "Использовать доверие системы",
        "Add a CA certificate…" => "Добавить сертификат CA…",
        "Add this CA certificate?" => "Добавить этот сертификат CA?",
        "Shell++ trusts it for this server only, never for other servers, SSH or your system. The server's certificate must be issued by it." => {
            "Shell++ будет доверять ему только для этого сервера. Это не затронет другие серверы, SSH или систему. Сертификат сервера должен быть выдан этим CA."
        }
        "Add this CA" => "Добавить CA",
        "This file holds no certificate. Choose a CA certificate in PEM or DER form." => {
            "В файле нет сертификата. Выберите сертификат CA в формате PEM или DER."
        }
        "The server's certificate is not issued by this CA. Nothing was added." => {
            "Сертификат сервера выдан другим CA. Ничего не добавлено."
        }
        "The server shows another certificate now. Nothing was trusted: check it again." => {
            "Сервер предъявил другой сертификат. Доверие не установлено. Проверьте его снова."
        }
        "Trusted by the system" => "Система доверяет",
        "Pinned certificate" => "Закреплённый сертификат",
        "Your CA" => "Ваш CA",
        "The server's certificate changed. Sync is stopped until you review it." => {
            "Сертификат сервера изменился. Синхронизация приостановлена до проверки."
        }
        "Review certificate…" => "Проверить сертификат…",
        "Until now this server's certificate was trusted. An unannounced change can mean an attack: if you did not change the certificate, do not continue." => {
            "Раньше сертификату сервера доверяли. Неожиданная замена может означать атаку. Если вы не меняли сертификат, не продолжайте."
        }
        "The server's certificate is not accepted. Check it and press Restore again, or recover only this device." => {
            "Сертификат сервера отклонён. Проверьте его и снова нажмите «Восстановить» или восстановите только это устройство."
        }
        "The server's certificate is not trusted. Sync is stopped until you review it." => {
            "Нет доверия к сертификату сервера. Синхронизация приостановлена до проверки."
        }
        "The certificate has expired or is not valid yet. Shell++ does not connect to it, even when trusted." => {
            "Сертификат просрочен или ещё не действует. Shell++ не подключится даже при наличии доверия."
        }
        "The certificate is not issued for this address. Shell++ does not connect to it, even when trusted." => {
            "Сертификат выдан для другого адреса. Shell++ не подключится даже при наличии доверия."
        }
        "Issued to" => "Кому выдан",
        "Issued by" => "Кем выдан",
        "SHA-256 fingerprint" => "Отпечаток SHA-256",
        "Trust this certificate" => "Доверять сертификату",
        "Sign in" => "Войти",
        "Create account" => "Создать аккаунт",
        "Email" => "Электронная почта",
        "The master password of this device. It stays the password of the account and of the local copy." => {
            "Мастер-пароль этого устройства останется паролем аккаунта и локальной копии."
        }
        "The master password of the account." => "Мастер-пароль аккаунта.",
        "Invitation code" => "Код приглашения",
        "This server registers by invitation: ask its owner for a code." => {
            "Регистрация на этом сервере по приглашениям. Запросите код у владельца."
        }
        "Connecting…" => "Подключение…",
        "Signing in on this device merges its local data into the account. A backup of the local data is written first." => {
            "При входе локальные данные объединятся с данными аккаунта. Сначала будет создана резервная копия."
        }
        "Two-step sign-in" => "Двухэтапный вход",
        "6-digit code from your authenticator app" => "6 цифр из приложения для аутентификации",
        "Verify" => "Проверить",
        "Connected" => "Подключено",
        "This device now syncs with your server." => {
            "Устройство синхронизируется с вашим сервером."
        }
        "Account" => "Аккаунт",
        "Signed out: sign in again to resume sync." => {
            "Вы вышли. Для возобновления синхронизации войдите снова."
        }
        "Synced" => "Синхронизировано",
        "Not synced yet" => "Ещё не синхронизировано",
        "not synced yet" => "ещё не синхронизировано",
        "Last error" => "Последняя ошибка",
        "Sync now" => "Синхронизировать",
        "Sign in again…" => "Войти снова…",
        "Devices…" => "Устройства…",
        "Review…" => "Проверить…",
        "Sign out…" => "Выйти…",
        "Delete account…" => "Удалить аккаунт…",
        "Recently deleted…" => "Недавно удалённые…",
        "Server state rolled back: the server holds older keys than this device. Bring it up to date only if you restored it from a backup." => {
            "Состояние сервера откатилось. На сервере более старые ключи. Обновляйте его только после восстановления из резервной копии."
        }
        "Bring the server up to date…" => "Обновить сервер…",
        "The account has newer keys: sign in again on this device." => {
            "Ключи аккаунта обновились. Войдите заново на этом устройстве."
        }
        "The server's copy of the recovery wrap does not match this account's recovery key. Reissue the recovery key." => {
            "Данные восстановления на сервере не соответствуют ключу восстановления аккаунта. Перевыпустите ключ."
        }
        "records from the server were refused as damaged or forged" => {
            "записей с сервера отклонено из-за повреждения или подделки"
        }
        "What syncs" => "Что синхронизировать",
        "Hosts and groups, including RDP" => "Хосты и группы, включая RDP",
        "Keys and identities" => "Ключи и учётные записи",
        "Forwarding rules" => "Правила проброса портов",
        "Custom terminal themes" => "Свои темы терминала",
        "Keyword highlighting rules" => "Правила подсветки ключевых слов",
        "Command history" => "История команд",
        "Connection log" => "Журнал подключений",
        "Per device. Turning a type off stops syncing it and deletes nothing." => {
            "Для каждого устройства отдельно. Отключение типа останавливает синхронизацию без удаления данных."
        }
        "Review sync" => "Проверка синхронизации",
        "Conflicts" => "Конфликты",
        "Two devices changed the same item. One change is in place; the other one is kept here." => {
            "Два устройства изменили одну запись. Одна версия применяется, другая сохранена здесь."
        }
        "Sync conflicts" => "Конфликты синхронизации",
        "No conflicts." => "Конфликтов нет.",
        "Compare versions" => "Сравнить версии",
        "Two devices changed this item at the same time. Keep one version; the other one is deleted." => {
            "Запись одновременно изменили на двух устройствах. Выберите одну версию. Вторая будет удалена."
        }
        "Current version" => "Текущая версия",
        "Other version" => "Другая версия",
        "Deleted" => "Удалено",
        "Missing" => "Отсутствует",
        "The revoked key stays revoked; the other fields come from the other version." => {
            "Ключ останется отозванным. Остальные поля будут взяты из другой версии."
        }
        "A revoked key stays revoked: the other version's deletion is not applied." => {
            "Ключ останется отозванным. Удаление из другой версии не применяется."
        }
        "This version of Shell++ cannot write this kind of item." => {
            "Эта версия Shell++ не поддерживает запись такого типа."
        }
        "This device cannot read the current version, so the other one does not replace it." => {
            "Устройство не может прочитать текущую версию. Замена невозможна."
        }
        "The versions differ only in their place in the list." => {
            "Версии отличаются только положением в списке."
        }
        "The versions hold the same values." => "Значения в обеих версиях совпадают.",
        "This device" => "Это устройство",
        "Device" => "Устройство",
        "Unknown device" => "Неизвестное устройство",
        "Keep this" => "Оставить эту",
        "Keep other" => "Оставить другую",
        "Conflict" => "Конфликт",
        "Sync kept another version of this item. Click to compare." => {
            "При синхронизации сохранена другая версия. Нажмите для сравнения."
        }
        "Possible duplicates" => "Возможные дубликаты",
        "Items created on two devices that look the same." => {
            "Похожие записи, созданные на двух устройствах."
        }
        "Compare…" => "Сравнить…",
        "Keep the one on the left or on the right: its links move to it and the other goes to Recently deleted. Or keep both." => {
            "Выберите левую или правую запись. Ссылки перейдут к ней, а другая запись попадёт в недавно удалённые. Можно оставить обе."
        }
        "Keep left" => "Оставить слева",
        "Keep right" => "Оставить справа",
        "Merge" => "Объединить",
        "Merge keeps the older key, with the other's certificate and passphrase where it has none. Its links move to it." => {
            "Сохранится более старый ключ. Из другого ключа будут перенесены ссылки и недостающие сертификат и парольная фраза."
        }
        "Created" => "Создано",
        "Changed" => "Изменено",
        "Review" => "Проверка",
        "Brought back" => "Восстановлено",
        "Deleted elsewhere long ago, but still here: they were restored to the server." => {
            "Эти записи давно удалены на другом устройстве, но остались здесь. Они восстановлены на сервере."
        }
        "Keep" => "Оставить",
        "Delete again" => "Удалить снова",
        "Nothing to review." => "Нет записей для проверки.",
        "Devices" => "Устройства",
        "this device" => "это устройство",
        "signed out" => "сеанс завершён",
        "Sign out" => "Выйти",
        "last seen" => "последняя активность",
        "Sign out of the account" => "Выйти из аккаунта",
        "Sync stops on this device. The local copy stays and opens with the same password." => {
            "Синхронизация на этом устройстве остановится. Локальная копия останется доступна по прежнему паролю."
        }
        "Also delete the local copy on this device" => {
            "Также удалить локальную копию на этом устройстве"
        }
        "Everything Shell++ keeps on this device is deleted: the vault, its backups and recordings, and the device key in the system keychain. Shell++ starts over with an empty vault; the data on the server stays." => {
            "Все данные Shell++ на этом устройстве будут удалены, включая хранилище, резервные копии, записи и ключ устройства в системной связке. Shell++ начнёт с пустого хранилища. На сервере данные сохранятся."
        }
        "Delete the local copy? This cannot be undone. The data on the server stays, and signing in on this device brings it back." => {
            "Удалить локальную копию? Это действие необратимо. Данные на сервере сохранятся и вернутся при входе."
        }
        "These files are only on this device, not on the server, and are deleted too:" => {
            "Эти файлы есть только на устройстве. Они также будут удалены"
        }
        "Delete and sign out" => "Удалить и выйти",
        "Delete the account" => "Удаление аккаунта",
        "The account and its data on the server are deleted. Every device keeps its local copy. Export your data first if you want a file of it." => {
            "Аккаунт и его данные на сервере будут удалены. На каждом устройстве останется локальная копия. Чтобы сохранить данные в файл, сначала экспортируйте их."
        }
        "Export data…" => "Экспорт данных…",
        "Delete account" => "Удалить аккаунт",
        "Bring the server up to date" => "Обновить сервер",
        "Sends the newer keys this device holds to the server, then the records the server lost. Do this only after restoring the server from a backup." => {
            "Сначала на сервер отправятся новые ключи устройства, затем утраченные сервером записи. Используйте только после восстановления сервера из резервной копии."
        }
        "Bring up to date" => "Обновить",
        "Sync stopped: the server sent a record sealed with a key this vault does not have. Shell++ does not accept such a key." => {
            "Синхронизация остановлена. Сервер прислал запись, зашифрованную ключом, которого нет в хранилище. Shell++ отклоняет такой ключ."
        }
        "Reset sync state of this vault…" => "Сбросить синхронизацию хранилища…",
        "Reset sync state of this vault" => "Сбросить синхронизацию хранилища",
        "Shell++ downloads the whole vault from the server again and compares it with this device. Nothing on this device is changed or deleted, and what the server lacks is sent back to it. Records sealed with a key the server does not hold are refused and counted as damaged." => {
            "Shell++ заново скачает всё хранилище с сервера и сравнит с этим устройством. Локальные данные не изменятся. Недостающие записи будут отправлены на сервер. Записи, зашифрованные отсутствующим на сервере ключом, будут отклонены как повреждённые."
        }
        "If this happens again, the server may be faulty or in someone else's hands." => {
            "Если это повторится, сервер может быть неисправен или захвачен посторонними."
        }
        "Reset sync state" => "Сбросить синхронизацию",
        "Restore from sync…" => "Восстановить через синхронизацию…",
        "Not a valid server address." => "Некорректный адрес сервера.",
        "Plain http:// is allowed only for localhost." => {
            "Протокол http:// разрешён только для localhost."
        }
        "The server did not answer." => "Сервер не ответил.",
        "Wrong email or password." => "Неверный адрес почты или пароль.",
        "Wrong code." => "Неверный код.",
        "The sign-in expired. Start again." => "Срок входа истёк. Начните заново.",
        "Too many attempts. Wait a little, then try again." => {
            "Слишком много попыток. Подождите и попробуйте снова."
        }
        "This server needs a valid invitation code." => {
            "Сервер требует действующий код приглашения."
        }
        "An account with this email exists: sign in instead." => {
            "Аккаунт с таким адресом уже существует. Войдите в него."
        }
        "This is not the master password of this device." => {
            "Неверный мастер-пароль этого устройства."
        }
        "The server sent unsafe key derivation parameters." => {
            "Сервер прислал небезопасные параметры выработки ключа."
        }
        "The server asked for weaker key derivation than this device uses. Nothing was sent." => {
            "Сервер запросил более слабые параметры выработки ключа. Ничего не отправлено."
        }
        "Weaker key derivation" => "Ослабление защиты ключа",
        "The server asks for weaker settings" => "Сервер запрашивает более слабые параметры",
        "To sign in, this device derives a key from your master password. The server asks it to use weaker settings than the ones it uses for this account now. Nothing was derived or sent yet." => {
            "Для входа устройство вырабатывает ключ из мастер-пароля. Сервер запросил более слабые параметры, чем используются для этого аккаунта сейчас. Ключ ещё не выработан, данные не отправлены."
        }
        "The server asks for" => "Запрос сервера",
        "This is expected after the password was changed on a device with weaker settings, such as a phone. Otherwise it can mean that someone poses as your server to make your password easier to guess: then cancel. If you go on, this device uses these settings for its local copy too." => {
            "Это ожидаемо после смены пароля на устройстве с более слабыми настройками, например телефоне. Иначе кто-то может выдавать себя за ваш сервер, чтобы упростить подбор пароля. В таком случае отмените вход. Если продолжите, эти настройки применятся и к локальной копии."
        }
        "Sign in with weaker settings" => "Войти с ослабленной защитой",
        "This vault belongs to another sync account, so it cannot join this one. To use another account without losing anything: export your data if you want to take it along (File > Export Data…), lock Shell++ and choose Forgot password? > Start with a new vault. The current vault is set aside, not deleted, and still opens with its master password; Shell++ starts empty, and you can connect it to the other account." => {
            "Хранилище принадлежит другому аккаунту. Для смены аккаунта при необходимости экспортируйте данные через «Файл» → «Экспорт данных…». Заблокируйте Shell++ и выберите «Забыли пароль?» → «Создать новое хранилище». Текущее хранилище сохранится отдельно и по-прежнему будет открываться мастер-паролем. Пустое хранилище можно подключить к другому аккаунту."
        }
        "The account's password settings differ from this device's: the password or email was changed on another device, or this device's password was changed or recovered without the account. Enter the account's current password and sign in again." => {
            "Параметры пароля аккаунта и устройства различаются. Пароль или почта могли измениться на другом устройстве, либо пароль здесь изменили или восстановили без аккаунта. Введите текущий пароль аккаунта и войдите снова."
        }
        "Server state rolled back: the server holds older keys than this device." => {
            "Состояние сервера откатилось. На сервере более старые ключи, чем на этом устройстве."
        }
        "The server sent data that does not open with this account's keys." => {
            "Данные сервера не удалось открыть ключами этого аккаунта."
        }
        "The server did not accept the request. Updating Shell++ or the server may help." => {
            "Сервер отклонил запрос. Попробуйте обновить Shell++ или сервер."
        }
        "The account was deleted on the server." => "Аккаунт удалён с сервера.",
        "The account is disabled on the server. Ask the server's administrator." => {
            "Аккаунт отключён на сервере. Обратитесь к администратору."
        }
        "The server does not allow this for this account." => {
            "Сервер запрещает это действие для аккаунта."
        }
        "The server does not know this account or item any more." => {
            "Аккаунт или запись больше не существуют на сервере."
        }
        "Another device changed the same thing at the same time. It is tried again." => {
            "Другое устройство одновременно изменило ту же запись. Повторяем попытку."
        }
        "Sync had to start over; it goes on by itself." => {
            "Потребовалось начать синхронизацию заново. Она продолжится автоматически."
        }
        "An item is too large for the server." => "Размер записи превышает ограничение сервера.",
        "The server's answer was too large." => "Ответ сервера слишком большой.",
        "The server has a problem right now. Sync tries again by itself." => {
            "Сервер временно неисправен. Синхронизация повторится автоматически."
        }
        "The account's storage on the server is full." => {
            "Место на сервере для этого аккаунта закончилось."
        }
        "The server's answer could not be read. Is the address that of a Shell++ server?" => {
            "Не удалось прочитать ответ. Проверьте адрес сервера Shell++."
        }
        "The server's certificate is not trusted." => "Нет доверия к сертификату сервера.",
        "The server's certificate changed." => "Сертификат сервера изменился.",
        "The server's data could not be read completely. Sync tries again." => {
            "Не удалось полностью прочитать данные сервера. Синхронизация повторится."
        }
        "The account's keys changed on another device." => {
            "Ключи аккаунта изменены на другом устройстве."
        }
        "This server speaks another version of the sync protocol. Update Shell++ or the server." => {
            "Сервер использует другую версию протокола синхронизации. Обновите Shell++ или сервер."
        }
        "The server sent a two-factor secret Shell++ cannot use. Nothing was turned on." => {
            "Секрет двухэтапного входа с сервера не поддерживается. Настройки не изменены."
        }
        "The server answered for another email than this account's. Nothing changed." => {
            "Сервер ответил для другого адреса почты. Ничего не изменилось."
        }
        "This device is already signed in to an account." => "На устройстве уже выполнен вход.",
        "This vault still belongs to your sync account. Sign in to the account in Account & Sync and change the password there, or untick “My old password may be compromised” to change it on this device only." => {
            "Хранилище привязано к аккаунту. Войдите в разделе «Аккаунт и синхронизация» и смените пароль там. Чтобы сменить пароль только здесь, снимите флажок «Мой старый пароль мог стать известен другим»."
        }
        "The server's copy of your recovery key is older than this device's, so neither key can recover the account now. Reissue the recovery key." => {
            "На сервере устаревшая копия ключа восстановления. Оба ключа сейчас не позволяют восстановить аккаунт. Перевыпустите ключ."
        }
        "This device is signed out of the account. Sign in again in Account & Sync first." => {
            "Сначала войдите на этом устройстве в разделе «Аккаунт и синхронизация»."
        }
        "Two-step sign-in…" => "Двухэтапный вход…",
        "Every new sign-in to the account will also ask for a code from an authenticator app." => {
            "При каждом новом входе также потребуется код из приложения для аутентификации."
        }
        "Add this key to your authenticator app (or open the link below on your phone), then enter the code it shows." => {
            "Добавьте ключ в приложение для аутентификации или откройте ссылку ниже на телефоне. Введите полученный код."
        }
        "Two-step sign-in is on." => "Двухэтапный вход включён.",
        "Change master password…" => "Изменить мастер-пароль…",
        "Change master password" => "Изменить мастер-пароль",
        "Change password" => "Изменить пароль",
        "Current master password" => "Текущий мастер-пароль",
        "New master password" => "Новый мастер-пароль",
        "Repeat the new password" => "Повторите новый пароль",
        "My old password may be compromised" => "Мой старый пароль мог стать известен другим",
        "Recommended. Also gives your personal vault a new key and replaces your recovery key, so the old password and the old recovery key stop working, on the server and in its backups." => {
            "Рекомендуется. Ключ личного хранилища и ключ восстановления будут заменены. Старые пароль и ключ восстановления больше не будут работать на сервере и в его резервных копиях."
        }
        "Recommended. Also gives your vault a new key and a new recovery key (kept in the vault, not shown), so older copies of it no longer open new data with the old password." => {
            "Рекомендуется. Хранилище получит новые ключи шифрования и восстановления. Ключ восстановления хранится внутри и не показывается. Старые копии хранилища не позволят открыть новые данные старым паролем."
        }
        "Only the password changes: your vault key and your recovery key stay as they are." => {
            "Меняется только пароль. Ключи хранилища и восстановления остаются прежними."
        }
        "Your other devices will be signed out and will ask for the new password." => {
            "На других устройствах потребуется заново войти с новым паролем."
        }
        "The new passwords do not match." => "Новые пароли не совпадают.",
        "Use at least 8 characters." => "Введите не менее 8 символов.",
        "The master password is changed. Other devices sign in again with it." => {
            "Мастер-пароль изменён. Войдите с ним на других устройствах."
        }
        "The master password is changed and your personal vault has a new key. Other devices sign in again with the new password." => {
            "Мастер-пароль изменён. У личного хранилища новый ключ. Войдите с новым паролем на других устройствах."
        }
        "The master password is changed, your personal vault has a new key, and the recovery key you saved is now the only one that works. Your other devices sign in again with the new password." => {
            "Мастер-пароль и ключ личного хранилища изменены. Действует только что сохранённый ключ восстановления. Войдите с новым паролем на других устройствах."
        }
        "Was this device lost or stolen?" => "Устройство потеряно или украдено?",
        "Revoke only" => "Только отозвать доступ",
        "Lost or stolen" => "Потеряно или украдено",
        "The device is signed out. Changing the password here gives you a new master password, a new vault key and a new recovery key, so the ones the device holds stop working. Nothing is wiped on it: if it was unlocked, change the passwords of your important hosts too." => {
            "Устройство отключено от аккаунта. Смена пароля заменит мастер-пароль, ключ хранилища и ключ восстановления. Старые перестанут действовать. Данные на устройстве не стираются. Если оно было разблокировано, смените и пароли важных хостов."
        }
        "The lost device stays signed out, but it still holds your old password and recovery key: change the password again as soon as you can." => {
            "Потерянное устройство отключено от аккаунта, но на нём остались старый пароль и ключ восстановления. Смените пароль ещё раз как можно скорее."
        }
        "Enter your account's recovery key and a new master password. The new password also becomes the account password; your other devices sign in again with it." => {
            "Введите ключ восстановления аккаунта и новый мастер-пароль. Он станет также паролем аккаунта. На других устройствах потребуется войти с ним заново."
        }
        "Recovery key" => "Ключ восстановления",
        "Two-step sign-in code (only if it is on)" => "Код двухэтапного входа (если включён)",
        "This recovery key does not open this device's data." => {
            "Этот ключ восстановления не открывает данные устройства."
        }
        "The server did not accept the recovery: the email may have changed on another device, or the key may be wrong." => {
            "Сервер отклонил восстановление. Возможно, на другом устройстве изменился адрес почты или ключ неверен."
        }
        "Recover only this device" => "Восстановить только это устройство",
        "You can recover the data on this device only: the new password then opens the local copy, and this device is signed out of the account until you sign in with the account password or recover through the server." => {
            "Можно восстановить только данные этого устройства. Новый пароль откроет локальную копию. Устройство выйдет из аккаунта до входа с паролем аккаунта или восстановления через сервер."
        }
        "With the recovery key of your account." => "С помощью ключа восстановления аккаунта.",
        "Finish" => "Завершить",
        "Copied. The clipboard is cleared in 30 seconds." => {
            "Скопировано. Буфер обмена очистится через 30 секунд."
        }
        "The key could not be copied. Write it down instead." => {
            "Не удалось скопировать ключ. Запишите его вручную."
        }
        "I saved the recovery key" => "Я сохранил ключ восстановления",
        "With the recovery key you can set a new master password if you forget yours. Show it to make a copy; reissue it if someone else may know it. Both ask for the master password." => {
            "Если забудете мастер-пароль, ключ восстановления позволит задать новый. Покажите ключ для копирования или перевыпустите его, если он мог стать известен другим. Оба действия требуют мастер-пароля."
        }
        "Show…" => "Показать…",
        "Reissue…" => "Перевыпустить…",
        "Reissue recovery key" => "Перевыпустить ключ восстановления",
        "Reissue" => "Перевыпустить",
        "Enter your master password to see the recovery key." => {
            "Введите мастер-пароль, чтобы увидеть ключ восстановления."
        }
        "A new recovery key replaces the current one, and your personal vault gets a new key; your other devices sign in again. Enter your master password to continue." => {
            "Ключ восстановления и ключ личного хранилища будут заменены. Другим устройствам потребуется войти заново. Для продолжения введите мастер-пароль."
        }
        "Keep a copy of this key outside this device, for example on paper." => {
            "Храните копию этого ключа вне устройства, например на бумаге."
        }
        "This is your new recovery key. Save it now: once you click Reissue, the old key stops working. Nothing changes before that." => {
            "Это новый ключ восстановления. Сохраните его сейчас. Старый ключ перестанет работать только после нажатия «Перевыпустить»."
        }
        "The change also replaces your recovery key with this new one. Save it now: once you click Change password, the old key stops working. Nothing changes before that." => {
            "Ключ восстановления также заменится на показанный здесь. Сохраните его сейчас. Старый ключ перестанет работать только после нажатия «Изменить пароль»."
        }
        "The new recovery key is in effect; the old one no longer works. Your other devices sign in again." => {
            "Новый ключ восстановления действует, старый больше не работает. На других устройствах потребуется войти заново."
        }
        "The server did not accept the change, so nothing changed: your password and recovery key are the ones from before. Discard the recovery key you were just shown: it is not valid. If another device changed the recovery key at the same time, sign in again on this device and use Show to see the valid one." => {
            "Сервер отклонил изменение. Пароль и ключ восстановления остались прежними. Только что показанный ключ недействителен, уничтожьте его копию. Если ключ одновременно сменили на другом устройстве, войдите заново и нажмите «Показать…» для просмотра действующего ключа."
        }
        "This device was signed out before the change was sent: the account was changed on another device, or by an earlier attempt from here. Keep the recovery key you were just shown for now and sign in again; then Show tells you which recovery key is valid." => {
            "Устройство вышло из аккаунта до отправки изменения. Аккаунт уже изменился на другом устройстве или при предыдущей попытке. Пока сохраните показанный ключ и войдите заново. Нажмите «Показать…», чтобы узнать действующий ключ."
        }
        "The server did not answer, so it is not known whether the change was made. Keep the recovery key you were just shown, and remember both passwords, until this device signs in again; then Show tells you which recovery key is valid." => {
            "Сервер не ответил. Неизвестно, принято ли изменение. До повторного входа сохраните показанный ключ и запомните оба пароля. Затем нажмите «Показать…» для проверки действующего ключа."
        }
        "The server did not answer, so it is not known whether the new recovery key was taken. Keep both the old one and the one you were just shown until this device signs in again; then Show tells you which one is valid." => {
            "Сервер не ответил. Неизвестно, принят ли новый ключ восстановления. Храните оба ключа до повторного входа, затем нажмите «Показать…» для проверки действующего ключа."
        }
        "The server made the change, but this device could not store it. The recovery key you were just shown is now your account's: keep it, and sign in again with the new password." => {
            "Сервер принял изменение, но устройство не смогло его сохранить. Показанный ключ восстановления теперь действует для аккаунта. Сохраните его и войдите с новым паролем."
        }
        "The server took the new recovery key, but this device could not store it. The key you were just shown is now your account's: keep it, and sign in again." => {
            "Сервер принял новый ключ восстановления, но устройство не смогло его сохранить. Показанный ключ теперь действует для аккаунта. Сохраните его и войдите заново."
        }
        "The recovery key could not be shown here. Open Settings ▸ Security ▸ Recovery key ▸ Show… now and save it." => {
            "Не удалось показать ключ восстановления. Откройте «Настройки» → «Безопасность» → «Ключ восстановления» → «Показать…» и сохраните его сейчас."
        }
        "This is the recovery key of your account. With it you can set a new master password if you forget yours. Save it now, outside this device; you can see it again in Settings ▸ Security." => {
            "Это ключ восстановления аккаунта. Если забудете мастер-пароль, с ним можно задать новый. Сохраните его сейчас вне устройства. Посмотреть ключ снова можно в разделе «Настройки» → «Безопасность»."
        }
        "Host details" => "Сведения о хосте",
        "New host" => "Новый хост",
        "Group details" => "Сведения о группе",
        "New group" => "Новая группа",
        "More actions" => "Другие действия",
        "Collapse panel" => "Свернуть панель",
        "Add Telnet" => "Добавить Telnet",
        "Move to" => "Переместить в",
        "IP or hostname" => "IP или имя хоста",
        "General" => "Основное",
        "Same as the address" => "Как в адресе",
        "Group name" => "Имя группы",
        "Parent Group" => "Родительская группа",
        "Top level" => "Верхний уровень",
        "Search groups" => "Поиск групп",
        "Nothing found" => "Ничего не найдено",
        "Tags" => "Теги",
        "Add a tag" => "Добавить тег",
        "Color" => "Цвет",
        "Notes" => "Заметки",
        "Anything worth remembering about this host" => "Что важно помнить об этом хосте",
        "Share this host" => "Поделиться хостом",
        "Port" => "Порт",
        "Saved password" => "Сохранённый пароль",
        "Show password" => "Показать пароль",
        "Hide password" => "Скрыть пароль",
        "Add identity, key or certificate" => "Добавить профиль, ключ или сертификат",
        "Identity" => "Профиль доступа",
        "Linked" => "Привязано",
        "Unlink" => "Отвязать",
        "Remove from this host" => "Убрать с хоста",
        "Missing item" => "Запись отсутствует",
        "Saved identities" => "Сохранённые профили доступа",
        "Name, for example the login" => "Имя, например логин",
        "Saved keys" => "Сохранённые ключи",
        "Add a key" => "Добавить ключ",
        "Paste a private key (OpenSSH format)" => "Вставьте закрытый ключ OpenSSH",
        "Choose a file\u{2026}" => "Выбрать файл…",
        "This key is protected by a passphrase." => "Этот ключ защищён парольной фразой.",
        "Store in vault" => "Хранить в хранилище",
        "Ask each time" => "Спрашивать каждый раз",
        "This key was already saved; the saved key is linked." => "Ключ уже сохранён и привязан.",
        "Paste an OpenSSH certificate (\u{2026}-cert-v01@openssh.com)" => {
            "Вставьте сертификат OpenSSH (…-cert-v01@openssh.com)"
        }
        "A certificate belongs to a key. Link a key first." => {
            "Сертификат связан с ключом. Сначала привяжите ключ."
        }
        "Attach" => "Прикрепить",
        "No snippets yet" => "Сниппетов пока нет",
        "Remove Telnet" => "Удалить Telnet",
        "UTF-8 (default)" => "UTF-8 (по умолчанию)",
        "Show more" => "Подробнее",
        "Show less" => "Свернуть",
        "Agent Forwarding" => "Проброс агента",
        "Allow legacy algorithms" => "Разрешить устаревшие алгоритмы",
        "Telnet is not encrypted: what you type, the login and password included, crosses the network as plain text." => {
            "Telnet не шифрует трафик. Весь ввод, включая логин и пароль, передаётся по сети открытым текстом."
        }
        "Shell++ also offers SHA-1 key exchange, SHA-1 MACs, ssh-rsa (SHA-1) host key and RSA key signatures and CBC ciphers to this host, after the modern ones. They are weak: turn this on only for an old server or device that offers nothing else." => {
            "После современных алгоритмов Shell++ предложит этому хосту обмен ключами и MAC на SHA-1, ключ хоста ssh-rsa и подписи RSA на SHA-1, а также шифры CBC. Эти алгоритмы слабы. Включайте только для старых устройств без других вариантов."
        }
        "While a session is open, anyone with root on this host can sign in elsewhere with your keys." => {
            "Пока сеанс открыт, любой с правами root на этом хосте может использовать ваши ключи для входа на другие серверы."
        }
        "Also offer the system agent's keys" => "Также предлагать ключи системного агента",
        "Ask before every signature" => "Спрашивать перед каждой подписью",
        "Each signature waits for your Allow in the session's tab." => {
            "Для каждой подписи нажмите «Разрешить» во вкладке сеанса."
        }
        "Startup snippet" => "Сниппет при запуске",
        "None" => "Нет",
        "Host Chaining" => "Цепочка хостов",
        "Add jump host" => "Добавить промежуточный хост",
        "Direct connection" => "Прямое подключение",
        "Proxy" => "Прокси",
        "Proxy address" => "Адрес прокси",
        "Proxy port" => "Порт прокси",
        "Proxy username" => "Логин прокси",
        "Proxy password" => "Пароль прокси",
        "Environment Variables" => "Переменные окружения",
        "NAME" => "ИМЯ",
        "value" => "значение",
        "Add variable" => "Добавить переменную",
        "Remove variable" => "Удалить переменную",
        "Charset" => "Кодировка",
        "As in settings (seconds)" => "Как в настройках (сек.)",
        "Record history" => "Записывать историю",
        "As in settings" => "Как в настройках",
        "Remove tag" => "Удалить тег",
        "In development" => "В разработке",
        "Remove host?" => "Удалить хост?",
        "The host is removed from this vault." => "Хост будет удалён из хранилища.",
        "Remove group?" => "Удалить группу?",
        "The group is empty and is removed." => "Пустая группа будет удалена.",
        "Its subgroups and hosts move one level up; then the group is removed." => {
            "Подгруппы и хосты перейдут на уровень выше, затем группа будет удалена."
        }
        "Removed" => "Удалено",
        "Duplicated" => "Копия создана",
        "Group created" => "Группа создана",
        "Create an identity" => "Создать профиль доступа",
        "The identity could not be created." => "Не удалось создать профиль доступа.",
        "Search hosts or type user@hostname" => "Поиск хостов или user@hostname",
        "Nothing to restore from the previous launch" => "Нет данных предыдущего запуска",
        "Reopen the windows, tabs and splits of the previous launch" => {
            "Открыть окна, вкладки и панели прошлого запуска"
        }
        "Create a workspace" => "Создать рабочее пространство",
        "Save the tabs and splits of this window under a name" => {
            "Сохранить вкладки и панели этого окна под заданным именем"
        }
        "Open sessions to saved hosts or local terminals first" => {
            "Сначала откройте сохранённый хост или локальный терминал"
        }
        "Production" => "Рабочая среда",
        "Enter a name" => "Введите имя",
        "The tabs and splits of this window to saved hosts and local terminals; quick connections are left out." => {
            "Сохраняются вкладки и панели с сохранёнными хостами и локальными терминалами. Быстрые подключения исключаются."
        }
        "Rename workspace" => "Переименовать рабочее пространство",
        "Workspace saved" => "Рабочее пространство сохранено",
        "The workspace was not saved" => "Не удалось сохранить рабочее пространство",
        "None of the workspace's hosts exists any more" => {
            "Все хосты рабочего пространства удалены"
        }
        "The workspace was not removed" => "Не удалось удалить рабочее пространство",
        "an unknown host" => "неизвестный хост",
        "Hosts you connect to appear here." => "Здесь появятся хосты, к которым вы подключались.",
        "No hosts or tabs match the search" => "Хостов и вкладок не найдено",
        "No hosts match the search" => "Хостов не найдено",
        "Search in output" => "Поиск в выводе",
        "Find text" => "Найти текст",
        "Search output and scrollback. Prefix with case: for exact case, word: for whole words or re: for regex." => {
            "Поиск по выводу и истории. Префикс case: учитывает регистр, word: ищет целые слова, re: включает регулярные выражения."
        }
        "Open a session in this pane to search its output." => {
            "Для поиска откройте сеанс на этой панели."
        }
        "No matches" => "Совпадений нет",
        "Previous match (Shift+Enter)" => "Предыдущее совпадение (Shift+Enter)",
        "Next match (Enter)" => "Следующее совпадение (Enter)",
        "Search snippets" => "Поиск сниппетов",
        "Run: insert and press Enter" => "Выполнить (вставить и нажать Enter)",
        "Click a snippet to put it at the prompt without running it." => {
            "Нажмите на сниппет, чтобы вставить его без выполнения."
        }
        "No snippets yet. Create them on the Snippets screen." => {
            "Сниппетов пока нет. Создайте их в разделе «Сниппеты»."
        }
        "No snippets match the search" => "Сниппетов не найдено",
        "Open a session in this pane to insert snippets." => {
            "Для вставки сниппета откройте сеанс на этой панели."
        }
        "This shell would run each line at once: use Run for a script of several lines." => {
            "Оболочка сразу выполнит каждую строку. Для многострочного скрипта выберите «Выполнить»."
        }
        "Family" => "Гарнитура",
        "Applies to all terminals." => "Для всех терминалов.",
        "Themes" => "Темы",
        "A theme you pick is used for this session and saved for this host." => {
            "Тема применяется к сеансу и сохраняется для хоста."
        }
        "A theme you pick is used for this session only." => {
            "Тема применяется только к этому сеансу."
        }
        "Open a session in this pane to change its theme." => {
            "Чтобы изменить тему, откройте сеанс на этой панели."
        }
        "The theme is used for this session, but it was not saved for the host." => {
            "Тема применена к сеансу. Сохранить её для хоста не удалось."
        }
        "Suggests the rest of a command from this host's history; Tab or → accepts it." => {
            "Подсказывает команды из истории хоста. Нажмите Tab или → для принятия."
        }
        "Broadcast input needs two connected panes" => {
            "Для группового ввода нужны две подключённые панели"
        }
        "Broadcast input" => "Групповой ввод",
        "What you type in a connected pane of a ticked tab goes to the connected panes of all of them." => {
            "Ввод в любой подключённой панели отмеченной вкладки отправляется во все подключённые панели отмеченных вкладок."
        }
        "Start" => "Начать",
        "Tab name" => "Имя вкладки",
        "Close this window?" => "Закрыть окно?",
        "Nothing from the previous launch could be restored." => {
            "Не удалось восстановить сеансы предыдущего запуска."
        }
        "A split tab needs two to four saved hosts" => {
            "Для разделения вкладки нужно от двух до четырёх сохранённых хостов"
        }
        "Looking for ports\u{2026}" => "Поиск портов…",
        "No serial ports found. Type the port name." => {
            "Последовательных портов нет. Введите имя порта."
        }
        "Not found now" => "Сейчас не найден",
        "The port name is too long" => "Слишком длинное имя порта",
        "The serial settings were not kept for the next time" => {
            "Не удалось сохранить параметры порта"
        }
        "Look for ports again" => "Повторить поиск портов",
        "Baud rate" => "Скорость (бод)",
        "Data bits" => "Биты данных",
        "Parity" => "Чётность",
        "Stop bits" => "Стоп-биты",
        "Flow control" => "Управление потоком",
        "Odd" => "Нечётная",
        "Even" => "Чётная",
        "Could not connect" => "Не удалось подключиться",
        "Resolving the address" => "Определение адреса",
        "Connecting to the server" => "Подключение к серверу",
        "Checking the host key" => "Проверка ключа хоста",
        "Authenticating" => "Аутентификация",
        "Opening the session" => "Открытие сеанса",
        "Starting the shell" => "Запуск оболочки",
        "The address was not found. Check the host name and the network connection." => {
            "Адрес не найден. Проверьте имя хоста и подключение к сети."
        }
        "The connection was refused. Check the port and that the SSH server is running." => {
            "Подключение отклонено. Проверьте порт и убедитесь, что SSH-сервер запущен."
        }
        "The connection timed out." => "Время ожидания подключения истекло.",
        "A network error occurred. Check the network connection." => {
            "Ошибка сети. Проверьте подключение."
        }
        "The host key was not accepted." => "Ключ хоста отклонён.",
        "The host key of this server is marked as revoked. The connection is blocked." => {
            "Ключ этого сервера отозван. Подключение заблокировано."
        }
        "Authentication failed. The server did not accept the username, password or key." => {
            "Ошибка входа. Сервер не принял имя пользователя, пароль или ключ."
        }
        "The connection was cancelled." => "Подключение отменено.",
        "The server and Shell++ could not agree on the SSH protocol." => {
            "Сервер и Shell++ не согласовали параметры SSH."
        }
        "The server offers only legacy (SHA-1 or CBC) algorithms. To connect anyway, turn on Allow legacy algorithms in the host's SSH settings (Quick connect never offers them: save the host first)." => {
            "Сервер поддерживает только устаревшие алгоритмы SHA-1 или CBC. Для подключения включите «Разрешить устаревшие алгоритмы» в настройках SSH хоста. Быстрое подключение их не поддерживает, сначала сохраните хост."
        }
        "The server offers only legacy (SHA-1 or CBC) algorithms. To connect anyway, turn on Allow legacy algorithms in the SSH settings of the host named above." => {
            "Сервер поддерживает только устаревшие алгоритмы SHA-1 или CBC. Для подключения включите «Разрешить устаревшие алгоритмы» в настройках SSH указанного выше хоста."
        }
        "The server refused to open the session." => "Сервер отказался открыть сеанс.",
        "The server closed the connection." => "Сервер закрыл соединение.",
        "The connection was lost. Check the network connection." => {
            "Соединение потеряно. Проверьте сеть."
        }
        "The server stopped answering (keepalive timeout)." => {
            "Сервер не ответил на проверку keepalive."
        }
        "The server closed the session without an exit code." => {
            "Сервер завершил сеанс без кода выхода."
        }
        "The private key cannot be used." => "Не удаётся использовать закрытый ключ.",
        "The proxy did not open the connection." => "Прокси не установил соединение.",
        "The proxy did not accept the username or password." => {
            "Прокси не принял имя пользователя или пароль."
        }
        "A jump host does not allow connections to the next host." => {
            "Промежуточный хост запрещает соединение со следующим хостом."
        }
        "Shell++ is locked. Unlock it and try again." => {
            "Shell++ заблокирован. Разблокируйте его и повторите попытку."
        }
        "The host no longer exists." => "Хост больше не существует.",
        "The address, port or username is not valid." => {
            "Неверный адрес, порт или имя пользователя."
        }
        "A jump host of this host is missing or listed twice, so it is not connected. Check Host Chaining in the host panel." => {
            "Промежуточный хост отсутствует или указан дважды. Подключение отменено. Проверьте цепочку хостов."
        }
        "The local shell could not be started." => "Не удалось запустить локальную оболочку.",
        "The serial port was not found. Check that the device is connected." => {
            "Последовательный порт не найден. Проверьте подключение устройства."
        }
        "The serial port is in use by another program, or access to it is denied." => {
            "Порт занят другой программой или доступ запрещён."
        }
        "The serial port does not accept these settings." => {
            "Последовательный порт не поддерживает эти параметры."
        }
        "The serial port could not be opened." => "Не удалось открыть последовательный порт.",
        "The serial device was disconnected." => "Устройство отключено от порта.",
        "Connection lost" => "Соединение потеряно",
        "Reconnect now" => "Переподключиться",
        "Reconnecting after Shell++ is unlocked" => "Переподключение после разблокировки Shell++",
        "Automatic reconnection is stopped." => "Автоподключение остановлено.",
        "Wrong password. Try again." => "Неверный пароль. Повторите попытку.",
        "Save the password in the encrypted storage" => {
            "Сохранить пароль в зашифрованном хранилище"
        }
        "Key passphrase" => "Парольная фраза ключа",
        "Wrong passphrase. Try again." => "Неверная парольная фраза. Попробуйте ещё раз.",
        "Remember until Shell++ locks or exits" => "Запомнить до блокировки или выхода из Shell++",
        "Save the passphrase in the encrypted storage" => {
            "Сохранить парольную фразу в зашифрованном хранилище"
        }
        "Kept in memory only, never written to disk." => "Только в памяти, без записи на диск.",
        "The server asks" => "Запрос сервера",
        "The server did not accept the answer. Try again." => {
            "Сервер не принял ответ. Повторите попытку."
        }
        "Answer" => "Ответ",
        "Sign with your key?" => "Подписать вашим ключом?",
        "The server asks your forwarded agent to sign with this key. Allow it only for something you started there, such as git or ssh to another host." => {
            "Сервер просит проброшенный агент подписать данные этим ключом. Разрешайте, только если сами запустили действие, например git или ssh к другому хосту."
        }
        "Allow" => "Разрешить",
        "Waiting for your answer: sign with your key?" => {
            "Ожидается ответ. Подписать вашим ключом?"
        }
        "The server asks to sign with your key. Open Shell++ to allow or deny." => {
            "Сервер просит подпись вашим ключом. Откройте Shell++, чтобы разрешить или отклонить запрос."
        }
        "Deny" => "Запретить",
        "At the proxy" => "На прокси",
        "A jump host of this host is missing or listed twice" => {
            "Промежуточный хост отсутствует или указан дважды"
        }
        "First connection to this server" => "Первое подключение к серверу",
        "Accept and save" => "Принять и сохранить",
        "Connect once" => "Подключиться один раз",
        "The host key has changed" => "Ключ хоста изменился",
        "Saved key" => "Сохранённый ключ",
        "Presented key" => "Предъявленный ключ",
        "Replace the saved key only when you know why it changed, for example after the administrator confirmed the new fingerprint." => {
            "Заменяйте сохранённый ключ, только если знаете причину изменения, например после подтверждения нового отпечатка администратором."
        }
        "Replace saved key" => "Заменить сохранённый ключ",
        "Revoked host key" => "Ключ хоста отозван",
        "There is no way to continue with this key." => "Продолжить с этим ключом нельзя.",
        "Search hosts, tag: user: port: group: or ssh user@host" => {
            "Поиск, tag: user: port: group: или ssh user@host"
        }
        "Search or ssh user@host" => "Поиск или ssh user@host",
        "Save host?" => "Сохранить хост?",
        "Host saved" => "Хост сохранён",
        "Save as host" => "Сохранить хост",
        "More ways to add hosts" => "Другие способы добавления",
        "New Group" => "Новая группа",
        "Serial" => "COM-порт",
        "Filter by tag" => "Фильтр по тегу",
        "Search tags" => "Поиск тегов",
        "Clear" => "Очистить",
        "No tags yet" => "Тегов пока нет",
        "No tags match" => "Тегов не найдено",
        "Manual" => "Вручную",
        "Date created" => "Дата создания",
        "Date modified" => "Дата изменения",
        "No hosts yet" => "Хостов пока нет",
        "Add a host to connect to it, or import your hosts from an SSH config file." => {
            "Добавьте хост для подключения или импортируйте хосты из конфигурации SSH."
        }
        "Create host" => "Создать хост",
        "Import OpenSSH config" => "Импорт конфигурации OpenSSH",
        "This group is empty" => "Группа пуста",
        "User" => "Пользователь",
        "Quick Connect" => "Быстрое подключение",
        "via SSH" => "по SSH",
        "via SFTP" => "по SFTP",
        "via RDP…" => "по RDP…",
        "via Telnet" => "по Telnet",
        "Hold Alt to open in a new window" => "Удерживайте Alt для открытия в новом окне",
        "Add to Workspace" => "В рабочее пространство",
        "New Workspace" => "Новое рабочее пространство",
        "Edit Host Details" => "Изменить хост",
        "Collaborate" => "Совместная работа",
        "Copy to" => "Копировать в",
        "Copy Link" => "Копировать ссылку",
        "Opens this host for anyone who has access to its vault in Shell++." => {
            "Открывает хост для всех, у кого есть доступ к этому хранилищу в Shell++."
        }
        "Another vault…" => "Другое хранилище…",
        "Link copied" => "Ссылка скопирована",
        "Move or copy to a vault" => "Переместить или скопировать в хранилище",
        "Search known hosts" => "Поиск известных хостов",
        "By address" => "По адресу",
        "By date added" => "По дате добавления",
        "By key type" => "По типу ключа",
        "Hashed host" => "Хешированный адрес",
        "revoked" => "отозван",
        "Fingerprint" => "Отпечаток",
        "Date added" => "Дата добавления",
        "No known hosts" => "Нет известных хостов",
        "A host's key is saved here when you trust it on the first connection. You can also import the hosts your OpenSSH client trusts, from ~/.ssh/known_hosts." => {
            "Здесь сохраняется ключ хоста, которому вы доверились при первом подключении. Можно также импортировать доверенные хосты OpenSSH из ~/.ssh/known_hosts."
        }
        "Import known hosts" => "Импорт известных хостов",
        "No known hosts match the search" => "По запросу нет известных хостов",
        "Known host" => "Известный хост",
        "Comment" => "Комментарий",
        "Saved hosts with this address" => "Сохранённые хосты с этим адресом",
        "In the hash" => "В хеше",
        "The address is stored as a hash. It is checked on every connection but cannot be shown." => {
            "Адрес хранится в виде хеша. Он проверяется при каждом подключении, но показать его нельзя."
        }
        "This key is revoked: every connection that presents it is blocked." => {
            "Ключ отозван. Все подключения с этим ключом блокируются."
        }
        "Remove known host?" => "Удалить известный хост?",
        "Known host removed" => "Известный хост удалён",
        "The known host could not be removed" => "Не удалось удалить известный хост",
        "The removal can no longer be undone" => "Отменить удаление уже нельзя",
        "Choose file" => "Выбрать файл",
        "Hashed entries are kept as they are and still checked on connect. @revoked entries become revoked keys; @cert-authority lines and negated (!) patterns are skipped." => {
            "Адреса в виде хешей сохранятся и будут проверяться при подключении. Ключи @revoked будут отмечены как отозванные. Строки @cert-authority и исключения (!) будут пропущены."
        }
        "Import finished" => "Импорт завершён",
        "Imported" => "Импортировано",
        "Already in the list" => "Уже в списке",
        "Skipped (@cert-authority, negated patterns)" => "Пропущено (@cert-authority, исключения)",
        "Invalid lines" => "Ошибочные строки",
        "The file was not found." => "Файл не найден.",
        "The file is larger than 16 MiB." => "Файл больше 16 МиБ.",
        "The import failed." => "Не удалось импортировать.",
        "Known hosts exported" => "Известные хосты экспортированы",
        "Known hosts could not be exported" => "Не удалось экспортировать известные хосты",
        "New forwarding" => "Новый проброс",
        "New forwarding of a type" => "Выбрать тип проброса",
        "Local forwarding" => "Локальный проброс",
        "Remote forwarding" => "Удалённый проброс",
        "Dynamic (SOCKS) forwarding" => "Динамический проброс (SOCKS)",
        "Search rules" => "Поиск правил",
        "Stopped" => "Остановлено",
        "Starting" => "Запуск",
        "Running" => "Работает",
        "No forwarding rules" => "Нет правил проброса",
        "A rule opens a port here or on a server and carries its connections through SSH." => {
            "Правило открывает порт на этом компьютере или сервере и передаёт соединения через SSH."
        }
        "No rules match the search" => "По запросу нет правил",
        "Add a host first: a rule goes through one of your SSH hosts." => {
            "Сначала добавьте SSH-хост, через который будет работать правило."
        }
        "This computer has no such address." => "У этого компьютера нет такого адреса.",
        "The server refused to listen on that port: it is in use or forwarding is off there." => {
            "Сервер не открыл порт. Порт занят или проброс запрещён."
        }
        "The connection is closed." => "Соединение закрыто.",
        "The server did not answer in time." => "Сервер не ответил вовремя.",
        "Stop" => "Остановить",
        "Remove forwarding rule?" => "Удалить правило проброса?",
        "Forwarding rule removed" => "Правило проброса удалено",
        "The rule could not be removed" => "Не удалось удалить правило",
        "The rule could not be brought back" => "Не удалось восстановить правило",
        "The rule could not be saved" => "Не удалось сохранить правило",
        "Forwarding rule" => "Правило проброса",
        "Remote" => "Удалённый",
        "Dynamic" => "Динамический",
        "A port on this computer leads to a service that the SSH host can reach." => {
            "Порт на этом компьютере ведёт к сервису, доступному с SSH-хоста."
        }
        "A port on the SSH host leads back to a service that this computer can reach." => {
            "Порт на SSH-хосте ведёт к сервису, доступному с этого компьютера."
        }
        "A SOCKS proxy on this computer: every connection through it goes via the SSH host." => {
            "Локальный SOCKS-прокси направляет все соединения через SSH-хост."
        }
        "Via host" => "Через хост",
        "Choose a host" => "Выберите хост",
        "Database" => "База данных",
        "Listen on this computer" => "Порт на этом компьютере",
        "Listen on the SSH host" => "Порт на SSH-хосте",
        "SOCKS proxy on this computer" => "Локальный SOCKS-прокси",
        "Destination, as the SSH host sees it" => "Адрес назначения со стороны SSH-хоста",
        "Destination, as this computer sees it" => "Адрес назначения с этого компьютера",
        "Start automatically" => "Автозапуск",
        "When I connect to the host" => "При подключении к хосту",
        "When the app starts" => "При запуске приложения",
        "While the app is locked, the rule waits for unlock." => {
            "Правило начнёт работать после разблокировки приложения."
        }
        "The port opens to every network this computer is on, not only to this computer." => {
            "Порт будет доступен во всех сетях этого компьютера."
        }
        "The port opens to every network of the SSH host. The server allows it only with GatewayPorts yes or clientspecified in its sshd_config." => {
            "Порт будет доступен во всех сетях SSH-хоста. Для этого в sshd_config сервера параметр GatewayPorts должен иметь значение yes или clientspecified."
        }
        "Create and start" => "Создать и запустить",
        "Skip wizard" => "Пропустить мастер",
        "The rule is saved in your personal vault." => "Правило сохранится в личном хранилище.",
        "What should the rule do?" => "Что должно делать правило?",
        "Which SSH host does it go through?" => "Через какой SSH-хост направлять соединения?",
        "Where does the port open on this computer?" => "Где открыть порт на этом компьютере?",
        "Where does the port open on the SSH host?" => "Где открыть порт на SSH-хосте?",
        "Where does the SOCKS proxy listen on this computer?" => {
            "Где запустить SOCKS-прокси на этом компьютере?"
        }
        "Where do its connections go, as the SSH host sees it?" => {
            "Куда направлять соединения с SSH-хоста?"
        }
        "Where do its connections go, as this computer sees it?" => {
            "Куда направлять соединения с этого компьютера?"
        }
        "Name the rule and check it" => "Задайте имя и проверьте правило",
        "The rule" => "Правило",
        "This computer" => "Этот компьютер",
        "Firewall" => "Брандмауэр",
        "SSH host" => "SSH-хост",
        "Service" => "Сервис",
        "Internet" => "Интернет",
        "port" => "порт",
        "Choose the host the rule goes through." => "Выберите хост для проброса.",
        "Enter a port from 1 to 65535." => "Введите порт от 1 до 65535.",
        "Enter an IP address or localhost." => "Введите IP-адрес или localhost.",
        "Enter the destination address." => "Введите адрес назначения.",
        "This is too long." => "Слишком длинное значение.",
        "This value is not valid." => "Недопустимое значение.",
        "Date" => "Дата",
        "Host" => "Хост",
        "Saved" => "Сохранено",
        "Newest first: click for oldest first" => {
            "Сначала новые. Нажмите для показа старых первыми"
        }
        "Oldest first: click for newest first" => {
            "Сначала старые. Нажмите для показа новых первыми"
        }
        "Show only saved entries" => "Показать только сохранённые",
        "Show every entry" => "Показать все записи",
        "Save: auto-cleanup keeps it" => "Сохранить при автоочистке",
        "Saved: click to let auto-cleanup remove it" => {
            "Сохранено. Нажмите, чтобы разрешить автоочистку"
        }
        "now" => "сейчас",
        "Another device" => "Другое устройство",
        "No connections yet" => "Подключений пока нет",
        "Each SSH session to a host is listed here with its start and end." => {
            "Здесь видны начало и конец каждого SSH-сеанса."
        }
        "No saved entries" => "Нет сохранённых записей",
        "The log could not be read." => "Не удалось прочитать журнал.",
        "The entry could not be saved" => "Не удалось сохранить запись",
        "Connection" => "Подключение",
        "Remote user" => "Удалённый пользователь",
        "Protocol" => "Протокол",
        "Started" => "Начало",
        "Ended" => "Конец",
        "How it ended" => "Причина завершения",
        "The output of this session was not recorded." => "Вывод этого сеанса не записывался.",
        "The output of this session was recorded." => "Вывод этого сеанса записан.",
        "Open recording" => "Открыть запись",
        "Session recording" => "Запись сеанса",
        "Search the output" => "Поиск по выводу",
        "Incomplete recording: the app stopped before the session ended. Its last output may be missing." => {
            "Запись неполная. Приложение закрылось до конца сеанса, часть вывода могла не сохраниться."
        }
        "Only the first 200 000 lines are shown. Export to .txt has all of them." => {
            "Показаны первые 200 000 строк. Экспорт в .txt сохранит все строки."
        }
        "The recording is not available on this device." => "Запись недоступна на этом устройстве.",
        "The recording could not be opened." => "Не удалось открыть запись.",
        "Export to .txt" => "Экспорт в .txt",
        "Export the recording as plain text?" => "Экспортировать запись как обычный текст?",
        "The .txt file is not encrypted, and session output can contain passwords, keys and tokens. Keep it where only you can read it." => {
            "Файл .txt не зашифрован. Вывод сеанса может содержать пароли, ключи и токены. Сохраните его там, где он доступен только вам."
        }
        "Recording exported" => "Запись экспортирована",
        "The recording could not be exported" => "Не удалось экспортировать запись",
        "Still open" => "Ещё открыт",
        "Closed" => "Закрыт",
        "The connection dropped" => "Связь прервана",
        "Unknown: the app stopped during the session" => {
            "Неизвестно. Приложение закрылось во время сеанса"
        }
        "New snippet" => "Новый сниппет",
        "More to create" => "Другие варианты",
        "New snippet package" => "Новый пакет сниппетов",
        "Shell History" => "История команд",
        "Search commands" => "Поиск команд",
        "All hosts" => "Все хосты",
        "Removed host" => "Удалённый хост",
        "Save as snippet" => "Сохранить как сниппет",
        "Commands typed in sessions to saved hosts, newest first. Commands that look like secrets are never kept." => {
            "Команды из сеансов на сохранённых хостах, начиная с последних. Команды, похожие на секреты, не сохраняются."
        }
        "No commands here yet." => "Команд пока нет.",
        "The history could not be read." => "Не удалось прочитать историю.",
        "Packages" => "Пакеты",
        "No snippets" => "Нет сниппетов",
        "A snippet is a script you run on your hosts again and again. {{name}} in it is asked for at run time." => {
            "Сниппет — это скрипт для повторного запуска на хостах. Значение {{name}} запрашивается при запуске."
        }
        "This package has no snippets yet." => "В пакете пока нет сниппетов.",
        "No targets" => "Нет целевых хостов",
        "Untitled snippet" => "Сниппет без названия",
        "Run" => "Запустить",
        "Remove snippet?" => "Удалить сниппет?",
        "Remove package?" => "Удалить пакет?",
        "Snippet removed" => "Сниппет удалён",
        "Package removed" => "Пакет удалён",
        "It could not be removed" => "Не удалось удалить",
        "It could not be brought back" => "Не удалось восстановить",
        "The snippet could not be saved" => "Не удалось сохранить сниппет",
        "Rename package" => "Переименовать пакет",
        "Deploy" => "Развёртывание",
        "Snippet" => "Сниппет",
        "Action description" => "Описание действия",
        "Restart nginx" => "Перезапуск nginx",
        "Package" => "Пакет",
        "No package" => "Без пакета",
        "Enter or a comma adds the tag." => "Enter или запятая добавляет тег.",
        "Script" => "Скрипт",
        "Generate from a description (beta)" => "Создать по описанию (бета)",
        "Restart nginx and show its status" => "Перезапусти nginx и покажи его состояние",
        "Describe what the script should do." => "Опишите, что должен делать скрипт.",
        "The generation address must be https://, or http:// on this computer." => {
            "Адрес сервиса должен начинаться с https:// или с http:// для локального сервиса."
        }
        "The generation service could not be reached." => {
            "Не удалось подключиться к сервису генерации."
        }
        "The generation service returned no script." => "Сервис генерации не вернул скрипт.",
        "{{name}} is asked for each time the snippet runs." => {
            "Значение {{name}} запрашивается при каждом запуске сниппета."
        }
        "Targets for execution" => "Хосты для запуска",
        "Run executes the script on each of these hosts and shows what it printed." => {
            "Скрипт выполнится на каждом из этих хостов. Вы увидите вывод."
        }
        "Add targets" => "Добавить хосты",
        "Not saved" => "Не сохранено",
        "Stay" => "Остаться",
        "Discard changes" => "Отменить изменения",
        "Save and run" => "Сохранить и запустить",
        "The changes in the panel are not saved. Discarded changes cannot be brought back." => {
            "Изменения в панели не сохранены. После отмены их нельзя восстановить."
        }
        "The snippet has changes that are not saved. A run uses the saved snippet, so they are saved first." => {
            "Изменения в сниппете будут сохранены перед запуском."
        }
        "Write the script to run." => "Напишите скрипт для запуска.",
        "Name the package." => "Введите название пакета.",
        "Values for the snippet" => "Значения для сниппета",
        "Each {{name}} of the script becomes the value typed here." => {
            "Вместо каждого {{name}} в скрипте будет подставлено введённое здесь значение."
        }
        "Run on these hosts?" => "Запустить на этих хостах?",
        "Run results" => "Результаты запуска",
        "Waiting" => "Ожидание",
        "Success" => "Успешно",
        "Timed out" => "Время истекло",
        "No output." => "Нет вывода.",
        "The output was cut: only its beginning is kept." => {
            "Вывод обрезан. Сохранено только начало."
        }
        "The run needs the session layer, which is not running." => {
            "Для запуска нужна служба сеансов. Сейчас она не работает."
        }
        "Run in split tab" => "Запустить в разделённой вкладке",
        "One pane per host; the script is typed in each terminal once it connects" => {
            "По одной панели на хост. Скрипт вводится в каждом терминале после подключения"
        }
        "Deleted objects stay here for 90 days, on this device only." => {
            "Удалённые объекты хранятся 90 дней только на этом устройстве."
        }
        "Search by name" => "Поиск по имени",
        "Delete forever" => "Удалить навсегда",
        "Empty trash" => "Очистить корзину",
        "Filter by type" => "Фильтр по типу",
        "All types" => "Все типы",
        "Where" => "Где",
        "Other vault" => "Другое хранилище",
        "Nothing deleted in the last 90 days" => "За последние 90 дней ничего не удалено",
        "No deleted objects match" => "Нет подходящих удалённых объектов",
        "Recently deleted could not be read." => "Не удалось загрузить список удалённых объектов.",
        "The action failed. Nothing was changed." => "Операция не удалась. Изменений нет.",
        "Deleted object" => "Удалённый объект",
        "Read only. Restore it to change it." => {
            "Только для чтения. Восстановите объект для редактирования."
        }
        "Fields" => "Поля",
        "Delete forever?" => "Удалить навсегда?",
        "Empty trash?" => "Очистить корзину?",
        "OpenSSH config" => "Конфигурация OpenSSH",
        "Shell++ export (JSON)" => "Экспорт Shell++ (JSON)",
        "PuTTY sessions" => "Сеансы PuTTY",
        "Hosts with patterns (Host *) are applied to the hosts they match and are not imported themselves." => {
            "Шаблоны (Host *) применяются к подходящим хостам. Сами шаблоны не импортируются."
        }
        "Key files" => "Файлы ключей",
        "Not read" => "Не прочитано",
        "The file names no hosts." => "В файле нет хостов.",
        "PuTTY has no saved sessions." => "В PuTTY нет сохранённых сеансов.",
        "The PuTTY sessions could not be read." => "Не удалось прочитать сеансы PuTTY.",
        "new" => "новый",
        "already exists" => "уже существует",
        "not imported" => "не импортирован",
        "new key" => "новый ключ",
        "already in the Keychain" => "уже в связке ключей",
        "protected by a passphrase" => "защищён парольной фразой",
        "file not found" => "файл не найден",
        "Save the passphrases in the vault" => "Сохранить парольные фразы в хранилище",
        "patterns applied to the hosts above" => "шаблонов применено к хостам выше",
        "Skipped (already imported)" => "Пропущено (уже импортированы)",
        "Keys added" => "Добавлено ключей",
        "Keys already in the Keychain" => "Ключи уже в связке",
        "Key files left out" => "Пропущено файлов ключей",
        "Hosts without their jump hosts (see their notes)" => {
            "Хосты без промежуточного хоста (см. заметки)"
        }
        "Commands neither run nor imported" => "Команды не запущены и не импортированы",
        "Hosts imported with Agent Forwarding turned off (see their notes)" => {
            "Хосты с отключённой переадресацией агента (см. заметки)"
        }
        "Reading…" => "Чтение…",
        "Columns such as label, address, port, username, group, tags and notes; the next step maps them." => {
            "На следующем шаге укажите столбцы для названия, адреса, порта, пользователя, группы, тегов и заметок."
        }
        "Save template…" => "Сохранить шаблон…",
        "Template saved." => "Шаблон сохранён.",
        "The template could not be saved." => "Не удалось сохранить шаблон.",
        "The file is larger than 16 MB or has more than 100,000 rows." => {
            "Файл больше 16 МБ или содержит более 100 000 строк."
        }
        "A quote in the file is never closed, so its rows cannot be told apart." => {
            "Незакрытая кавычка мешает определить границы строк."
        }
        "Character set" => "Кодировка",
        "Delimiter" => "Разделитель",
        "Tab" => "Табуляция",
        "First row is a header" => "Первая строка содержит заголовки",
        "Columns" => "Столбцы",
        "Choose the column that holds the address." => "Выберите столбец с адресом.",
        "This file holds passwords in clear text. They are stored encrypted in the vault; delete the file after the import." => {
            "Этот файл содержит пароли в открытом виде. В хранилище они будут зашифрованы. Удалите файл после импорта."
        }
        "The file has no rows." => "Файл не содержит строк.",
        "Skipped (already exist)" => "Пропущено (уже существуют)",
        "Groups added" => "Добавлено групп",
        "The source file still holds the passwords in clear text: delete it." => {
            "Удалите исходный файл. В нём остались пароли в открытом виде."
        }
        "Termix hosts (JSON)" => "Хосты Termix (JSON)",
        "Choose a Termix host export. Includes SSH passwords and keys when present. A matching host without credentials can get its imported key." => {
            "Выберите файл экспорта хостов Termix. Пароли и ключи SSH будут импортированы при наличии. Хосту без учётных данных можно назначить соответствующий ключ."
        }
        "Choose a valid Termix host export." => "Выберите корректный файл экспорта хостов Termix.",
        "Existing hosts linked to keys" => "Существующие хосты с назначенными ключами",
        "The export contains private keys. Import stores them in Keychain and links matching hosts that have no credentials." => {
            "В файле есть закрытые ключи. Они сохранятся в связке ключей и будут назначены подходящим хостам без учётных данных."
        }
        "Checking for updates…" => "Проверка обновлений…",
        "Enter a label." => "Введите название.",
        "Use at most 256 characters." => "Допускается до 256 символов.",
        "Paste a key, choose a file or drop one." => "Вставьте ключ, выберите или перетащите файл.",
        "This text is too long for a key." => "Слишком длинный текст ключа.",
        "This key type, size or encryption is not supported." => {
            "Тип, длина или шифрование ключа не поддерживаются."
        }
        "This is not a private key in a supported format." => {
            "Ожидается закрытый ключ в поддерживаемом формате."
        }
        "Enter the passphrase of this key." => "Введите парольную фразу ключа.",
        "Use at most 1024 bytes." => "Допускается до 1024 байт.",
        "This key has no passphrase." => "У этого ключа нет парольной фразы.",
        "The passphrase does not open this key." => "Неверная парольная фраза ключа.",
        "Enter an IP address or a host name." => "Введите IP-адрес или имя хоста.",
        "Use an IP address or a host name without spaces, @, / or brackets." => {
            "Введите IP-адрес или имя хоста без пробелов, @, / и скобок."
        }
        "A group needs a name." => "Введите имя группы.",
        "Enter a name." => "Введите имя.",
        "Paste a key or choose a file." => "Вставьте ключ или выберите файл.",
        "This key type or size is not supported." => "Тип или длина ключа не поддерживаются.",
        "Use a private key in the OpenSSH format." => {
            "Используйте закрытый ключ в формате OpenSSH."
        }
        "Paste a certificate." => "Вставьте сертификат.",
        "This is not a user certificate for the linked key." => {
            "Ожидается сертификат пользователя для связанного ключа."
        }
        "Paste one OpenSSH certificate line." => "Вставьте одну строку сертификата OpenSSH.",
        "Enter a port." => "Введите порт.",
        "Use a port from 1 to 65535." => "Укажите порт от 1 до 65535.",
        "Use 0 to 3600 seconds; 0 turns keepalive off." => {
            "Укажите интервал от 0 до 3600 секунд. 0 отключает keepalive."
        }
        "Use an encoding label such as utf-8." => "Укажите кодировку, например utf-8.",
        "This field is required." => "Обязательное поле.",
        "This value is too long." => "Слишком длинное значение.",
        "This value is too short." => "Слишком короткое значение.",
        "This number is out of range." => "Число вне допустимого диапазона.",
        "This name is already used." => "Это имя уже используется.",
        "There are too many items." => "Слишком много объектов.",
        "A group cannot go inside itself." => "Нельзя поместить группу в саму себя.",
        "Groups cannot be nested this deep." => "Достигнут предел вложенности групп.",
        "The linked item no longer exists." => "Связанный объект больше не существует.",
        "The server and Shell++ have no key exchange algorithm in common." => {
            "Нет общего с сервером алгоритма обмена ключами."
        }
        "The server and Shell++ have no host key algorithm in common." => {
            "Нет общего с сервером алгоритма ключа хоста."
        }
        "The server and Shell++ have no cipher in common." => {
            "Нет общего с сервером алгоритма шифрования."
        }
        "The server and Shell++ have no MAC algorithm in common." => {
            "Нет общего с сервером алгоритма MAC."
        }
        "The server and Shell++ have no compression method in common." => {
            "Нет общего с сервером метода сжатия."
        }
        "a link to a folder" => "ссылка на папку",
        "a broken link" => "нерабочая ссылка",
        "a special file" => "специальный файл",
        "a name that is not UTF-8" => "имя не в кодировке UTF-8",
        "Snippet package" => "Пакет сниппетов",
        "Highlighting rule" => "Правило подсветки",
        "Credential binding" => "Привязка учётных данных",
        "Log entry" => "Запись журнала",
        "Workspace" => "Рабочее пространство",
        "This part of Shell++ is not built yet." => "Этот раздел Shell++ ещё в разработке.",
        "Menu" => "Меню",
        "Switch vault" => "Сменить хранилище",
        "Next Tab" => "Следующая вкладка",
        "Previous Tab" => "Предыдущая вкладка",
        "Close Tab" => "Закрыть вкладку",
        "Documentation" => "Документация",
        "Report an Issue" => "Сообщить о проблеме",
        "Check for Updates" => "Проверить обновления",
        "About Shell++" => "О Shell++",
        "Exit Shell++?" => "Выйти из Shell++?",
        "New Tab" => "Новая вкладка",
        "No notifications" => "Нет уведомлений",
        "Dismiss" => "Скрыть",
        "Another Shell++ window is using this data directory. Close it and start Shell++ again." => {
            "Другое окно Shell++ уже использует эту папку данных. Закройте его и снова запустите Shell++."
        }
        "This data was written by a newer version of Shell++. Update Shell++ to open it." => {
            "Эти данные сохранены более новой версией Shell++. Обновите приложение, чтобы их открыть."
        }
        "Shell++ could not open its data directory." => "Не удалось открыть папку данных Shell++.",
        "History entry" => "Запись истории",
        "History hint" => "Подсказка истории",
        "Connection log entry" => "Запись журнала подключений",
        "Last session" => "Последний сеанс",
        "Device name" => "Имя устройства",
        "Vault name" => "Имя хранилища",
        "Copy system information" => "Копировать сведения о системе",
        "App version, OS, CPU architecture, theme and zoom only" => {
            "Только версия приложения, ОС, архитектура процессора, тема и масштаб"
        }
        "Copy current path" => "Скопировать текущий путь",
        "Retry failed" => "Повторить неудачные",
        "Copy output" => "Скопировать вывод",
        "Stop waiting and cancel queued hosts" => "Остановить ожидание и отменить очередь хостов",
        "Already submitted commands may continue on the server" => {
            "Уже отправленные команды могут продолжить работу на сервере"
        }
        "Retry failed..." => "Повторить неудачные…",
        "Search history" => "Поиск по истории",
        "Clear history" => "Очистить историю",
        "Delete from history" => "Удалить из истории",
        "Click a command to put it at the prompt without running it." => {
            "Нажмите на команду, чтобы вставить её без запуска."
        }
        "Open a session to a saved host to see its command history." => {
            "Подключитесь к сохранённому хосту, чтобы увидеть его историю команд."
        }
        "Jump to end" => "Перейти в конец",
        "Loading command history…" => "Загрузка истории команд…",
        "No commands match the current filters." => "Нет команд, подходящих под выбранные фильтры.",
        "Values are inserted as typed. Check spaces, quotes, and shell operators before running." => {
            "Значения вставляются как есть. Перед запуском проверьте пробелы, кавычки и операторы оболочки."
        }
        "Command preview" => "Предпросмотр команды",
        "The command has an unresolved variable." => "В команде осталась переменная без значения.",
        "Command history is kept for saved hosts only. Save this host to keep the commands you run." => {
            "История команд ведётся только для сохранённых хостов. Сохраните хост, чтобы запоминать команды."
        }
        "Commands you run on this host appear here." => {
            "Здесь появятся команды, выполненные на этом хосте."
        }
        "No matching commands" => "Подходящих команд нет",
        "Recording is off for this host. Turn it on in Settings > Terminal or in the host's settings." => {
            "Запись отключена. Включите её в разделе «Терминал» настроек приложения или в настройках хоста."
        }
        "The history could not be read. Try again." => {
            "Не удалось прочитать историю. Повторите попытку."
        }
        "Save frequent commands as snippets?" => "Сохранить частые команды как сниппеты?",
        "Your most used commands on this host. You can edit them before saving." => {
            "Частые команды на этом хосте. Перед сохранением их можно изменить."
        }
        "Saved as snippets of this host" => "Сохранено в сниппетах этого хоста",
        "The snippets could not be saved" => "Не удалось сохранить сниппеты",
        "Clear the history of this host?" => "Очистить историю этого хоста?",
        "Every recorded command of this host is removed. This cannot be undone." => {
            "Все записанные команды этого хоста будут удалены. Это действие нельзя отменить."
        }
        _ => en,
    }
}

#[cfg(test)]
#[path = "language_tests.rs"]
mod tests;
