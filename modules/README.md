# Модули SecOps Studio

Каждый инструмент приложения описывается в отдельной подпапке `modules/<id>/module.json` —
без перекомпиляции Rust-кода. После добавления или изменения файла нажмите **«Перезагрузить модули»**
в разделе **Настройки → Модули и инструменты**.

## Структура `module.json`

- `id` — уникальный идентификатор папки/модуля.
- `name` — имя функции для модели (`snake_case`).
- `enabled` — `true` / `false` (можно переключать прямо из интерфейса настроек).
- `scope` — когда инструмент передаётся модели:
  - `"workspace"` — при открытой рабочей папке;
  - `"pcap"` — при прикреплённом PCAP-файле;
  - `"always"` — доступен всегда (при открытой рабочей папке, в режиме агента).
- `access` — подпись уровня прав в интерфейсе (`чтение`, `подтверждение`, `выбор файла`, `сеть`).
- `runner`:
  - `type: "sandbox_fs"` — безопасное действие песочницы рабочей папки (`list_files`, `read_file`, `search_text`, `propose_edit`, `propose_create`, `propose_patch`).
  - `type: "cli"` — запуск внешней программы или скрипта напрямую (без `cmd.exe`/`powershell -c`, что исключает shell-инъекции).

## Подстановки и защита параметров в `cli`-модулях

В массиве `args` (или `steps[].args`) доступны:
- `{{module_dir}}` — путь к папке данного модуля (удобно для `python {{module_dir}}/script.py`);
- `{{pcap_path}}` — канонический путь к выбранному пользователем PCAP-файлу;
- `{{workspace_root}}` — канонический путь к открытой рабочей папке;
- `{{tshark_path}}` — путь к TShark из настроек;
- `{{param.<имя>}}` — аргумент, переданный моделью и проверенный через `arg_rules`.

Доступные пресеты `arg_rules.<имя>.preset`:
- `"host_or_ip"` — буквы, цифры, `._:-`, запрет ведущего `-`;
- `"port_list"` — только `0-9,-`;
- `"alnum_dash"` — `a-zA-Z0-9_-`;
- `"workspace_path"` — существующий файл/папка строго внутри рабочей папки;
- `"safe_text"` — текст без управляющих символов и ведущего `-`.
- `"private_ipv4_host"` — один частный IPv4-адрес или 127.0.0.1;
- `"private_ipv4_cidr"` — частная подсеть IPv4 от /24 до /32;
- `"limited_tcp_ports"` — список или диапазоны TCP-портов от 1 до 65535, не более 128 портов за запуск.

В комплект входят `get_local_network_info` (Windows), `nmap_discover` и
`nmap_service_scan`. Для сетевых проверок требуется Nmap и подтверждение
пользователя. Обнаружение версий служб само по себе не доказывает наличие
уязвимостей. В Linux и macOS адрес или подсеть пока нужно указывать вручную.

## Пример модуля для Nmap (с обязательным подтверждением запуска)

Создайте папку `modules/nmap_port_check/module.json`:

```json
{
  "id": "nmap_port_check",
  "name": "nmap_port_check",
  "enabled": true,
  "description": "Проверка указанных TCP-портов хоста через Nmap",
  "model_description": "Scan specific TCP ports on an authorized host using Nmap. Requires user confirmation.",
  "access": "сеть · подтверждение",
  "scope": "always",
  "parameters": {
    "type": "object",
    "properties": {
      "target": { "type": "string", "description": "Target IPv4 or hostname" },
      "ports": { "type": "string", "description": "Ports e.g. 22,80,443" }
    },
    "required": ["target", "ports"]
  },
  "runner": {
    "type": "cli",
    "executables": ["C:\\Program Files (x86)\\Nmap\\nmap.exe", "nmap.exe", "nmap"],
    "missing_hint": "Установите Nmap",
    "require_confirm": true,
    "timeout_sec": 30,
    "max_output_chars": 4000,
    "untrusted_output": true,
    "arg_rules": {
      "target": { "preset": "host_or_ip", "max_len": 128 },
      "ports": { "preset": "port_list", "max_len": 64 }
    },
    "args": ["-n", "-sT", "-Pn", "-p", "{{param.ports}}", "{{param.target}}"]
  }
}
```
