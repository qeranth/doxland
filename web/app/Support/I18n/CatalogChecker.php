<?php

declare(strict_types=1);

namespace App\Support\I18n;

use Throwable;

final class CatalogChecker
{
    public const MAX_DEPTH = 6;

    public const MAX_VALUE_BYTES = 8192;

    public const GROUPS = ['account', 'admin', BotCatalog::GROUP, 'client', 'common', 'community', 'public', 'validation'];

    private const SEGMENT = '/\A[A-Za-z0-9_]{1,64}\z/';

    private const GROUP_FILE = '/\A([a-z][a-z0-9_]{0,31})\.php\z/';

    private const PLACEHOLDER = '/:([A-Za-z][A-Za-z0-9_]*)/';

    private const HTML = '/<[A-Za-z\/!?]|&(?:[A-Za-z][A-Za-z0-9]{1,31}|#[0-9]{1,7}|#[xX][0-9A-Fa-f]{1,6});/';

    private const FORBIDDEN = '/[\x{0000}-\x{0009}\x{000B}-\x{001F}\x{007F}-\x{009F}\x{202A}-\x{202E}\x{2066}-\x{2069}\x{FEFF}]/u';

    private const CONDITION = '/\A\s*(?:\{[^}]*\}|\[[^\]]*\])/';

    private const SAMPLES = [0, 1, 2, 3, 4, 5, 6, 7, 10, 11, 12, 14, 19, 20, 21, 22, 25, 99, 100, 101, 102, 111, 1000, 1001, 10000, 100000, 1000000, 2000000, 1000000000];

    /** @param list<string> $htmlKeys */
    public function __construct(
        private readonly Locales $locales,
        private readonly PluralSelector $plurals,
        private readonly array $htmlKeys,
    ) {}

    /**
     * @param  list<string>  $codes
     * @return list<string>
     */
    public function check(string $langPath, array $codes, bool $strictDirectories): array
    {
        $issues = $this->checkRegistry($codes);
        $source = $this->locales->fallback();
        $groups = $this->groups($langPath.'/'.$source->code, $source->code, $issues);
        if ($groups === []) {
            $issues[] = $source->code.': no lang groups found';

            return $issues;
        }
        foreach (array_diff($groups, self::GROUPS) as $unknown) {
            $issues[] = $source->code.'/'.$unknown.'.php: not a registered lang group';
        }
        $reference = [];
        foreach ($groups as $group) {
            $reference[$group] = $this->load($langPath.'/'.$source->code.'/'.$group.'.php', $source->code.'/'.$group.'.php', $issues);
        }
        foreach ($codes as $code) {
            $locale = $this->locales->find($code);
            if ($locale === null) {
                $issues[] = $code.': not in the locale registry';

                continue;
            }
            $this->checkLocale($langPath, $locale, $reference, $issues);
        }
        if ($strictDirectories) {
            $this->checkDirectories($langPath, $issues);
        }

        return $issues;
    }

    /**
     * @param  list<string>  $codes
     * @return list<string>
     */
    private function checkRegistry(array $codes): array
    {
        $issues = [];
        foreach ($codes as $code) {
            $locale = $this->locales->find($code);
            if ($locale === null) {
                continue;
            }
            foreach (self::SAMPLES as $sample) {
                $category = $this->plurals->category($locale->code, $sample);
                if (! in_array($category, $locale->plurals, true)) {
                    $issues[] = $locale->code.': registry plural forms miss the "'.$category.'" category (count '.$sample.')';
                    break;
                }
            }
        }

        return $issues;
    }

    /**
     * @param  array<string, array<string, string>|null>  $reference
     * @param  list<string>  $issues
     */
    private function checkLocale(string $langPath, Locale $locale, array $reference, array &$issues): void
    {
        $directory = $langPath.'/'.$locale->code;
        if (! is_dir($directory) || is_link($directory)) {
            $issues[] = $locale->code.': lang directory missing';

            return;
        }
        $present = $this->groups($directory, $locale->code, $issues);
        foreach (array_diff($present, array_keys($reference)) as $extra) {
            $issues[] = $locale->code.'/'.$extra.'.php: group does not exist in '.$this->locales->fallback()->code;
        }
        foreach ($reference as $group => $sourceLines) {
            $label = $locale->code.'/'.$group.'.php';
            if (! in_array($group, $present, true)) {
                $issues[] = $label.': group missing';

                continue;
            }
            $lines = $locale->code === $this->locales->fallback()->code
                ? $sourceLines
                : $this->load($directory.'/'.$group.'.php', $label, $issues);
            if ($lines === null || $sourceLines === null) {
                continue;
            }
            $this->compare($label, $group, $locale, $sourceLines, $lines, $issues);
        }
    }

    /**
     * @param  array<string, string>  $source
     * @param  array<string, string>  $lines
     * @param  list<string>  $issues
     */
    private function compare(string $label, string $group, Locale $locale, array $source, array $lines, array &$issues): void
    {
        foreach (array_diff_key($source, $lines) as $key => $unused) {
            $issues[] = $label.': '.$key.': missing';
        }
        foreach (array_diff_key($lines, $source) as $key => $unused) {
            $issues[] = $label.': '.$key.': not in '.$this->locales->fallback()->code;
        }
        foreach (array_intersect_key($lines, $source) as $key => $value) {
            foreach ($this->valueProblems($group, $key, $value, $source[$key], $locale) as $problem) {
                $issues[] = $label.': '.$key.': '.$problem;
            }
        }
    }

    /** @return list<string> */
    private function valueProblems(string $group, string $key, string $value, string $sourceValue, Locale $locale): array
    {
        $problems = [];
        if (trim($value) === '') {
            return ['empty value'];
        }
        if ($group === BotCatalog::GROUP) {
            if (str_contains($value, '|')) {
                $problems[] = 'contains "|": bot messages have no plural forms';
            }
            if (mb_strlen($value, '8bit') > BotCatalog::MAX_VALUE_BYTES) {
                $problems[] = 'longer than '.BotCatalog::MAX_VALUE_BYTES.' bytes, the bot message limit';
            }
        }
        if (mb_strlen($value, '8bit') > self::MAX_VALUE_BYTES) {
            $problems[] = 'longer than '.self::MAX_VALUE_BYTES.' bytes';
        }
        if (! mb_check_encoding($value, 'UTF-8')) {
            return [...$problems, 'not valid UTF-8'];
        }
        if (preg_match(self::FORBIDDEN, $value) === 1) {
            $problems[] = 'contains control, bidi embedding or isolate characters';
        }
        if (! in_array($key, $this->htmlKeys, true) && preg_match(self::HTML, $value) === 1) {
            $problems[] = 'contains html';
        }
        $plural = str_contains($sourceValue, '|');
        if ($plural) {
            $forms = explode('|', $value);
            if (count($forms) !== count($locale->plurals)) {
                $problems[] = 'needs '.count($locale->plurals).' plural forms ('.implode('|', $locale->plurals).'), has '.count($forms);
            }
            foreach ($forms as $index => $form) {
                if (trim($form) === '') {
                    $problems[] = 'plural form '.($index + 1).' is empty';
                }
                if (preg_match(self::CONDITION, $form) === 1) {
                    $problems[] = 'plural form '.($index + 1).' uses a count condition; forms follow the registry order instead';
                }
            }
        } elseif (str_contains($value, '|')) {
            $problems[] = 'contains "|" but the source is not a plural message';
        }
        $expected = self::placeholders($sourceValue);
        $actual = self::placeholders($value);
        if ($expected !== $actual) {
            $problems[] = 'placeholders differ: expected ['.implode(', ', $expected).'], found ['.implode(', ', $actual).']';
        }

        return $problems;
    }

    /** @return list<string> */
    private static function placeholders(string $value): array
    {
        preg_match_all(self::PLACEHOLDER, $value, $matches);
        $names = array_values(array_unique(array_map(static fn (string $name): string => ':'.$name, $matches[1])));
        sort($names, SORT_STRING);

        return $names;
    }

    /**
     * @param  list<string>  $issues
     * @return list<string>
     */
    private function groups(string $directory, string $code, array &$issues): array
    {
        $entries = is_dir($directory) ? scandir($directory) : false;
        if ($entries === false) {
            return [];
        }
        $groups = [];
        foreach ($entries as $entry) {
            if ($entry === '.' || $entry === '..') {
                continue;
            }
            $path = $directory.'/'.$entry;
            if (preg_match(self::GROUP_FILE, $entry, $match) !== 1 || ! is_file($path) || is_link($path)) {
                $issues[] = $code.'/'.$entry.': not a lang group file';

                continue;
            }
            $groups[] = $match[1];
        }
        sort($groups, SORT_STRING);

        return $groups;
    }

    /**
     * @param  list<string>  $issues
     * @return array<string, string>|null
     */
    private function load(string $path, string $label, array &$issues): ?array
    {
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
        $flat = [];
        $this->flatten($lines, '', 1, $label, $flat, $issues);

        return $flat;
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
            $key = $prefix === '' ? $segment : $prefix.'.'.$segment;
            if (preg_match(self::SEGMENT, $segment) !== 1) {
                $issues[] = $label.': '.($prefix === '' ? '(root)' : $prefix).': invalid key segment';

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

    /** @param list<string> $issues */
    private function checkDirectories(string $langPath, array &$issues): void
    {
        $entries = is_dir($langPath) ? scandir($langPath) : false;
        if ($entries === false) {
            $issues[] = 'lang: directory missing';

            return;
        }
        foreach ($entries as $entry) {
            if ($entry === '.' || $entry === '..') {
                continue;
            }
            if ($this->locales->find($entry) === null) {
                $issues[] = 'lang/'.$entry.': not a registered locale';
            }
        }
    }
}
