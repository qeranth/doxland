<?php

declare(strict_types=1);

namespace Tests\Support;

trait BuildsDocuments
{
    /**
     * @param  array<array-key, mixed>  $document
     * @return array<string, mixed>
     */
    protected static function documentContent(array $document): array
    {
        return ['mode' => 'document', 'view' => $document['view'], 'document' => $document];
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    protected static function textDocument(string $text, array $overrides = []): array
    {
        $lines = self::sourceLines($text);
        $blocks = [];
        $start = null;
        foreach ([...$lines, ''] as $index => $line) {
            if ($line !== '' && $start === null) {
                $start = $index;
            } elseif ($line === '' && $start !== null) {
                $blocks[] = [
                    'type' => 'paragraph', 'from' => $start + 1, 'to' => $index, 'dir' => 'ltr', 'lang' => 'en', 'reflow' => false, 'joins' => [],
                    'lines' => array_map(static fn (string $text): array => [['t', $text]], array_slice($lines, $start, $index - $start)),
                ];
                $start = null;
            }
        }

        return array_merge(self::documentBase($text, 'auto', 'text', 'text'), ['blocks' => $blocks], $overrides);
    }

    /**
     * @param  list<list<array{0: string, 1: string}>>|null  $spans
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    protected static function codeDocument(string $text, string $lang = 'python', ?array $spans = null, array $overrides = []): array
    {
        $lines = self::sourceLines($text);
        $spans ??= array_map(static fn (string $line): array => $line === '' ? [] : [['tx', $line]], $lines);
        $spans = array_map(static fn (array $line): array => array_values(array_filter($line, static fn (array $span): bool => $span[1] !== '')), $spans);
        $blocks = $lines === [] ? [] : [[
            'type' => 'code', 'from' => 1, 'to' => count($lines), 'lang' => $lang, 'confidence' => 100, 'source' => 'whole',
            'fence' => null, 'highlighted' => true, 'outline' => [], 'lines' => $spans,
        ]];

        return array_merge(self::documentBase($text, 'code', 'code', $lang), ['blocks' => $blocks], $overrides);
    }

    /** @return array<string, mixed> */
    private static function documentBase(string $text, string $view, string $kind, string $codeLang): array
    {
        $lines = self::sourceLines($text);
        $words = (int) preg_match_all('/[\p{L}\p{N}]+/u', $text);
        $bytes = mb_strlen($text, '8bit');

        return [
            'v' => 1,
            'engine' => 1,
            'view' => $view,
            'kind' => $kind,
            'confidence' => 90,
            'lang' => 'en',
            'lang_confidence' => 96,
            'script' => 'Latn',
            'dir' => 'ltr',
            'code_lang' => $codeLang,
            'stats' => [
                'bytes' => $bytes,
                'chars' => mb_strlen($text),
                'words' => $words,
                'lines' => count($lines),
                'cjk_chars' => 0,
                'reading_seconds' => intdiv(60 * $words + 229, 230),
            ],
            'observations' => [
                'bom' => false,
                'line_endings' => str_contains($text, "\n") ? 'lf' : 'none',
                'final_newline' => str_ends_with($text, "\n"),
                'tabs' => count(array_filter($lines, static fn (string $line): bool => str_contains($line, "\t"))),
                'trailing_spaces' => count(array_filter($lines, static fn (string $line): bool => $line !== rtrim($line, " \t"))),
                'invisible' => 0,
                'invisible_line' => null,
                'bidi' => 0,
                'bidi_line' => null,
                'controls' => 0,
                'controls_line' => null,
            ],
            'shown' => ['lines' => count($lines), 'bytes' => $bytes],
            'truncated' => false,
            'degraded' => null,
        ];
    }

    /** @return list<string> */
    private static function sourceLines(string $text): array
    {
        if ($text === '') {
            return [];
        }

        return explode("\n", str_ends_with($text, "\n") ? mb_substr($text, 0, -1, '8bit') : $text);
    }

    /**
     * @param  array<array-key, mixed>  $data
     * @return array<array-key, mixed>
     */
    protected static function patched(array $data, string $path, mixed $value): array
    {
        $keys = explode('.', $path);
        $first = array_shift($keys);
        $key = ctype_digit($first) ? (int) $first : $first;
        if ($keys === []) {
            $data[$key] = $value;

            return $data;
        }
        $child = $data[$key] ?? [];
        $data[$key] = self::patched(is_array($child) ? $child : [], implode('.', $keys), $value);

        return $data;
    }

    /**
     * @param  array<array-key, mixed>  $data
     * @return array<array-key, mixed>
     */
    protected static function without(array $data, string $path): array
    {
        $keys = explode('.', $path);
        $first = array_shift($keys);
        $key = ctype_digit($first) ? (int) $first : $first;
        if ($keys === []) {
            unset($data[$key]);

            return $data;
        }
        $child = $data[$key] ?? [];
        $data[$key] = self::without(is_array($child) ? $child : [], implode('.', $keys));

        return $data;
    }
}
