<?php

declare(strict_types=1);

namespace App\Core\Data\Intel;

final class Vocabulary
{
    public const VIEWS = ['auto', 'text', 'code'];

    public const ROUTE_VIEWS = ['text', 'code'];

    public const DIRS = ['ltr', 'rtl'];

    public const LANGS = [
        'ar', 'bn', 'cs', 'de', 'en', 'es', 'fa', 'fil', 'fr', 'hi', 'id', 'it', 'ja', 'ko',
        'ms', 'nl', 'pl', 'pt-BR', 'ro', 'ru', 'sw', 'th', 'tr', 'uk', 'ur', 'vi', 'zh-CN',
    ];

    public const UNDETERMINED = 'und';

    public const SCRIPTS = [
        'Latn', 'Cyrl', 'Grek', 'Armn', 'Hebr', 'Arab', 'Deva', 'Beng', 'Guru', 'Gujr', 'Taml', 'Telu', 'Knda',
        'Mlym', 'Sinh', 'Thai', 'Laoo', 'Khmr', 'Mymr', 'Geor', 'Ethi', 'Hang', 'Hani', 'Jpan', 'Zyyy', 'Zzzz',
    ];

    public const LANGUAGES = [
        'text', 'bash', 'batch', 'c', 'clojure', 'cpp', 'csharp', 'css', 'd', 'diff', 'erlang', 'go', 'groovy',
        'haskell', 'html', 'java', 'javascript', 'json', 'latex', 'lisp', 'lua', 'makefile', 'markdown', 'matlab',
        'objc', 'ocaml', 'pascal', 'perl', 'php', 'python', 'r', 'regex', 'ruby', 'rust', 'scala', 'sql', 'tcl',
        'xml', 'yaml',
    ];

    public const CLASSES = [
        'tx', 'co', 're', 'st', 'es', 'nu', 'cn', 'op', 'kw', 'fn', 'ty',
        'tg', 'at', 'va', 'pp', 'hd', 'em', 'ad', 'de', 'ch', 'pu', 'er',
    ];

    public const LEVELS = ['trace', 'debug', 'info', 'notice', 'warn', 'error', 'fatal'];

    public const DIFF_OPS = ['meta', 'hunk', 'ctx', 'add', 'del', 'note'];

    public const ROLES = ['art', 'table', 'indent'];

    public const SOURCES = ['fence', 'indent', 'detect', 'whole'];

    public const OUTLINE_KINDS = ['function', 'class', 'type', 'module', 'table'];

    public const FORMATS = ['json', 'yaml', 'xml', 'csv', 'tsv'];

    public const DELIMITERS = [',', ';', "\t", '|'];

    public const ERRORS = [
        'json' => ['unexpected_character', 'unexpected_end', 'invalid_escape', 'invalid_number', 'control_character', 'depth', 'trailing_content'],
        'xml' => ['unexpected_character', 'unclosed_tag', 'mismatched_tag', 'bad_attribute', 'duplicate_attribute', 'bad_reference', 'unexpected_end', 'depth', 'trailing_content'],
        'yaml' => ['tab_indent', 'bad_indent', 'unclosed_quote', 'unclosed_flow', 'duplicate_key', 'bad_mapping', 'depth'],
        'csv' => ['unclosed_quote', 'bad_quote', 'field_count'],
        'tsv' => ['unclosed_quote', 'bad_quote', 'field_count'],
    ];

    public const LINE_ENDINGS = ['lf', 'crlf', 'mixed', 'none'];

    public const DEGRADED = ['size', 'budget', 'time', 'spans', 'plain'];

    public const BLOCK_TYPES = ['paragraph', 'pre', 'code', 'data', 'log', 'diff', 'heading', 'list', 'quote', 'rule'];

    public const MARKDOWN_BLOCKS = ['heading', 'list', 'quote', 'rule'];

    public const TEXT_VIEW_BLOCKS = ['paragraph', 'pre'];

    /** @return list<string> */
    public static function langsWithUndetermined(): array
    {
        return [...self::LANGS, self::UNDETERMINED];
    }
}
