<?php

declare(strict_types=1);

namespace App\View;

use Illuminate\Support\HtmlString;
use JsonException;
use RuntimeException;

final class Keyboard
{
    public const SCOPES = ['everywhere', 'signed_in', 'staff', 'list', 'paste', 'paste_signed_in', 'form'];

    public const MAX_ROWS = 64;

    private const KEY = '/\A(?:(?:Ctrl|Alt|Meta|Shift)\+)?(?:[\x21-\x7E]|Escape|Enter|Tab|ArrowUp|ArrowDown|ArrowLeft|ArrowRight|Home|End)\z/';

    /** @var list<array{keys: list<list<string>>, scope: string, action: string}>|null */
    private static ?array $rows = null;

    /** @return list<array{keys: list<list<string>>, scope: string, action: string}> */
    public static function rows(): array
    {
        if (self::$rows === null) {
            $path = resource_path('data/keyboard.json');
            $json = is_file($path) ? file_get_contents($path) : false;
            if (! is_string($json)) {
                throw new RuntimeException('keyboard.json is missing');
            }
            self::$rows = self::parse($json);
        }

        return self::$rows;
    }

    /** @return list<array{keys: list<list<string>>, scope: string, action: string}> */
    public static function parse(string $json): array
    {
        try {
            $data = json_decode($json, true, 8, JSON_THROW_ON_ERROR);
        } catch (JsonException) {
            throw new RuntimeException('keyboard.json is not valid JSON');
        }
        if (! is_array($data) || ($data['version'] ?? null) !== 1 || ! is_array($data['rows'] ?? null) || ! array_is_list($data['rows'])
            || $data['rows'] === [] || count($data['rows']) > self::MAX_ROWS) {
            throw new RuntimeException('keyboard.json has no valid rows');
        }
        $rows = [];
        $actions = [];
        foreach ($data['rows'] as $row) {
            if (! is_array($row) || ! is_string($row['action'] ?? null) || preg_match('/\A[a-z][a-z_]{0,31}\z/', $row['action']) !== 1
                || ! in_array($row['scope'] ?? null, self::SCOPES, true) || isset($actions[$row['action']])) {
                throw new RuntimeException('keyboard.json has an invalid row');
            }
            $rows[] = ['keys' => self::keys($row['keys'] ?? null), 'scope' => $row['scope'], 'action' => $row['action']];
            $actions[$row['action']] = true;
        }

        return $rows;
    }

    /** @param list<list<string>> $keys */
    public static function html(array $keys): HtmlString
    {
        $alternatives = [];
        foreach ($keys as $sequence) {
            $alternatives[] = implode(' ', array_map(self::combo(...), $sequence));
        }

        return new HtmlString(implode(' '.e(Text::get('public.keyboard.or')).' ', $alternatives));
    }

    private static function combo(string $key): string
    {
        $parts = preg_match('/\A(Ctrl|Alt|Meta|Shift)\+(.+)\z/', $key, $match) === 1 ? [$match[1], $match[2]] : [$key];

        return implode('+', array_map(static fn (string $part): string => '<kbd dir="ltr">'.e($part).'</kbd>', $parts));
    }

    /** @return list<list<string>> */
    private static function keys(mixed $keys): array
    {
        if (! is_array($keys) || ! array_is_list($keys) || $keys === [] || count($keys) > 4) {
            throw new RuntimeException('keyboard.json has invalid keys');
        }
        $out = [];
        foreach ($keys as $sequence) {
            if (! is_array($sequence) || ! array_is_list($sequence) || $sequence === [] || count($sequence) > 2) {
                throw new RuntimeException('keyboard.json has an invalid key sequence');
            }
            $parsed = [];
            foreach ($sequence as $key) {
                if (! is_string($key) || preg_match(self::KEY, $key) !== 1) {
                    throw new RuntimeException('keyboard.json has an invalid key');
                }
                $parsed[] = $key;
            }
            $out[] = $parsed;
        }

        return $out;
    }
}
