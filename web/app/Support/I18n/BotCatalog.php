<?php

declare(strict_types=1);

namespace App\Support\I18n;

use JsonException;
use Throwable;

final readonly class BotCatalog
{
    public const VERSION = 1;

    public const GROUP = 'bot';

    public const MAX_VALUE_BYTES = 4096;

    public const MAX_KEYS = 1024;

    private const MAX_DEPTH = 6;

    private const SEGMENT = '/\A[A-Za-z0-9_]{1,64}\z/';

    private const PLACEHOLDER = '/:([A-Za-z][A-Za-z0-9_]*)/';

    private const FORBIDDEN = '/[\x{0000}-\x{0009}\x{000B}-\x{001F}\x{007F}-\x{009F}\x{202A}-\x{202E}\x{2066}-\x{2069}\x{FEFF}]/u';

    public function __construct(private Locales $locales) {}

    public function build(string $langPath): BotCatalogResult
    {
        $issues = [];
        $source = $this->locales->fallback()->code;
        $reference = $this->messages($langPath, $source, $issues);
        $botKeys = array_filter(array_keys($reference ?? []), static fn (string $key): bool => str_starts_with($key, self::GROUP.'.'));
        if ($reference === null || $botKeys === []) {
            $issues[] = $source.'/'.self::GROUP.'.php: the source locale has no bot messages';

            return new BotCatalogResult(null, $issues);
        }
        if (count($reference) > self::MAX_KEYS) {
            $issues[] = $source.': more than '.self::MAX_KEYS.' bot messages';

            return new BotCatalogResult(null, $issues);
        }
        foreach ($reference as $key => $value) {
            foreach (self::problems($value, $value) as $problem) {
                $issues[] = $source.': '.$key.': '.$problem;
            }
        }

        $locales = [];
        $fallback = [];
        $native = [];
        foreach ($this->locales->all() as $code => $locale) {
            $native[$code] = $locale->native;
            $lines = $code === $source ? $reference : ($this->messages($langPath, $code, $issues) ?? []);
            foreach (array_diff_key($lines, $reference) as $key => $unused) {
                $issues[] = $code.': '.$key.': not in '.$source;
            }
            $merged = [];
            foreach ($reference as $key => $english) {
                $value = $lines[$key] ?? null;
                if ($value === null) {
                    $merged[$key] = $english;
                    $fallback[$code] = true;

                    continue;
                }
                foreach (self::problems($value, $english) as $problem) {
                    $issues[] = $code.': '.$key.': '.$problem;
                }
                $merged[$key] = $value;
            }
            ksort($merged, SORT_STRING);
            $locales[$code] = $merged;
        }
        if ($issues !== []) {
            return new BotCatalogResult(null, $issues);
        }
        ksort($locales, SORT_STRING);
        ksort($native, SORT_STRING);
        $fallbackCodes = array_keys($fallback);
        sort($fallbackCodes, SORT_STRING);

        return new BotCatalogResult([
            'fallback' => $fallbackCodes,
            'locales' => $locales,
            'native' => $native,
            'v' => self::VERSION,
        ], []);
    }

    /**
     * @param  array{fallback: list<string>, locales: array<string, array<string, string>>, native: array<string, string>, v: int}  $document
     *
     * @throws JsonException
     */
    public static function encode(array $document): string
    {
        return json_encode(self::sorted($document), JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR);
    }

    /** @return list<string> */
    public static function problems(string $value, string $source): array
    {
        if (! mb_check_encoding($value, 'UTF-8')) {
            return ['not valid UTF-8'];
        }
        $problems = [];
        if (trim($value) === '') {
            $problems[] = 'empty value';
        }
        if (mb_strlen($value, '8bit') > self::MAX_VALUE_BYTES) {
            $problems[] = 'longer than '.self::MAX_VALUE_BYTES.' bytes';
        }
        if (preg_match(self::FORBIDDEN, $value) === 1) {
            $problems[] = 'contains a control character other than a newline, or a bidi embedding';
        }
        if (str_contains($value, '|')) {
            $problems[] = 'contains "|": bot messages have no plural forms';
        }
        if (self::placeholders($value) !== self::placeholders($source)) {
            $problems[] = 'placeholders differ from the source';
        }

        return $problems;
    }

    /**
     * @param  list<string>  $issues
     * @return array<string, string>|null
     */
    private function messages(string $langPath, string $code, array &$issues): ?array
    {
        $directory = $langPath.'/'.$code;
        $bot = $this->load($directory.'/'.self::GROUP.'.php', $code.'/'.self::GROUP.'.php', $issues);
        $public = $this->load($directory.'/public.php', $code.'/public.php', $issues);
        if ($bot === null && $public === null) {
            return null;
        }
        $flat = [];
        if ($bot !== null) {
            $this->flatten($bot, self::GROUP, 1, $code.'/'.self::GROUP.'.php', $flat, $issues);
        }
        $kinds = $public['kinds'] ?? null;
        if (is_array($kinds)) {
            $this->flatten($kinds, 'public.kinds', 2, $code.'/public.php', $flat, $issues);
        } elseif ($public !== null) {
            $issues[] = $code.'/public.php: kinds: missing';
        }
        $community = $this->load($directory.'/community.php', $code.'/community.php', $issues);
        $badges = $community['badges'] ?? null;
        if (is_array($badges)) {
            foreach ($badges as $badge => $lines) {
                $name = is_array($lines) ? ($lines['name'] ?? null) : null;
                if (is_string($badge) && preg_match('/\A[a-z_]{3,24}\z/', $badge) === 1 && is_string($name)) {
                    $flat['community.badges.'.$badge.'.name'] = $name;
                }
            }
        }
        $contest = $community['contest'] ?? null;
        $themes = is_array($contest) ? ($contest['themes'] ?? null) : null;
        if (is_array($themes)) {
            $this->flatten($themes, 'community.contest.themes', 3, $code.'/community.php', $flat, $issues);
        }

        return $flat;
    }

    /**
     * @param  list<string>  $issues
     * @return array<mixed>|null
     */
    private function load(string $path, string $label, array &$issues): ?array
    {
        if (! is_file($path) || is_link($path)) {
            return null;
        }
        try {
            $lines = (static fn (string $file): mixed => require $file)($path);
        } catch (Throwable $exception) {
            $issues[] = $label.': cannot be loaded ('.$exception::class.')';

            return null;
        }
        if (! is_array($lines)) {
            $issues[] = $label.': does not return an array';

            return null;
        }

        return $lines;
    }

    /**
     * @param  array<mixed>  $lines
     * @param  array<string, string>  $flat
     * @param  list<string>  $issues
     */
    private function flatten(array $lines, string $prefix, int $depth, string $label, array &$flat, array &$issues): void
    {
        foreach ($lines as $segment => $value) {
            $segment = (string) $segment;
            $key = $prefix.'.'.$segment;
            if (preg_match(self::SEGMENT, $segment) !== 1) {
                $issues[] = $label.': '.$prefix.': invalid key segment';

                continue;
            }
            if (is_array($value)) {
                if ($depth >= self::MAX_DEPTH) {
                    $issues[] = $label.': '.$key.': nested deeper than '.self::MAX_DEPTH.' levels';

                    continue;
                }
                $this->flatten($value, $key, $depth + 1, $label, $flat, $issues);

                continue;
            }
            if (! is_string($value)) {
                $issues[] = $label.': '.$key.': not a string';

                continue;
            }
            $flat[$key] = $value;
        }
    }

    /** @return list<string> */
    private static function placeholders(string $value): array
    {
        preg_match_all(self::PLACEHOLDER, $value, $matches);
        $names = array_values(array_unique($matches[1]));
        sort($names, SORT_STRING);

        return $names;
    }

    private static function sorted(mixed $value): mixed
    {
        if (! is_array($value)) {
            return $value;
        }
        if (! array_is_list($value)) {
            ksort($value, SORT_STRING);
        }

        return array_map(self::sorted(...), $value);
    }
}
