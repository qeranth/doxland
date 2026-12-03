<?php

declare(strict_types=1);

namespace App\Support\I18n;

use App\Core\MisconfiguredService;

final class Locales
{
    public const CODE = '/\A[a-z]{2,3}(?:-[A-Z]{2})?\z/';

    private const TAG = '/\A[a-z]{1,8}(?:-[a-z0-9]{1,8})*\z/';

    private const LANG = '/\A[a-z]{2,3}(?:-[A-Za-z0-9]{2,8})*\z/';

    /** @param non-empty-array<non-empty-string, Locale> $locales */
    private function __construct(
        private readonly array $locales,
        private readonly Locale $fallback,
    ) {}

    public static function fromConfig(mixed $locales, mixed $fallback): self
    {
        if (! is_array($locales) || $locales === [] || count($locales) > 64) {
            throw new MisconfiguredService('doxland.locales');
        }
        $parsed = [];
        $claimed = [];
        foreach ($locales as $code => $entry) {
            $locale = self::parseEntry($code, $entry);
            foreach ([...$locale->aliases, ...$locale->exclude] as $tag) {
                if (isset($claimed[$tag])) {
                    throw new MisconfiguredService('doxland.locales.'.$locale->code);
                }
                $claimed[$tag] = true;
            }
            $parsed[$locale->code] = $locale;
        }
        if (! is_string($fallback) || ! isset($parsed[$fallback])) {
            throw new MisconfiguredService('doxland.fallback_locale');
        }

        return new self($parsed, $parsed[$fallback]);
    }

    private static function parseEntry(mixed $code, mixed $entry): Locale
    {
        if (! is_string($code) || preg_match(self::CODE, $code) !== 1 || ! is_array($entry)) {
            throw new MisconfiguredService('doxland.locales');
        }
        $native = $entry['native'] ?? null;
        $dir = $entry['dir'] ?? null;
        $lang = $entry['lang'] ?? null;
        $aliases = self::tags($entry['aliases'] ?? null);
        $exclude = self::tags($entry['exclude'] ?? null);
        $plurals = self::plurals($entry['plurals'] ?? null);
        if (! is_string($native) || $native === '' || mb_strlen($native) > 40 || preg_match('/[\p{C}<>&"\']/u', $native) === 1
            || ($dir !== 'ltr' && $dir !== 'rtl')
            || ! is_string($lang) || preg_match(self::LANG, $lang) !== 1
            || $aliases === null || $aliases === [] || $exclude === null || $plurals === null) {
            throw new MisconfiguredService('doxland.locales.'.$code);
        }

        return new Locale($code, $native, $dir, $lang, $aliases, $exclude, $plurals);
    }

    /** @return list<non-empty-string>|null */
    private static function tags(mixed $value): ?array
    {
        if (! is_array($value) || ! array_is_list($value) || count($value) > 16) {
            return null;
        }
        $tags = [];
        foreach ($value as $tag) {
            if (! is_string($tag) || $tag === '' || mb_strlen($tag) > 35 || preg_match(self::TAG, $tag) !== 1) {
                return null;
            }
            $tags[] = $tag;
        }

        return $tags;
    }

    /** @return non-empty-list<value-of<Locale::CATEGORIES>>|null */
    private static function plurals(mixed $value): ?array
    {
        if (! is_array($value) || ! array_is_list($value) || $value === []) {
            return null;
        }
        $order = array_flip(Locale::CATEGORIES);
        $previous = -1;
        $plurals = [];
        foreach ($value as $category) {
            if (! is_string($category) || ! isset($order[$category]) || $order[$category] <= $previous) {
                return null;
            }
            $previous = $order[$category];
            $plurals[] = $category;
        }

        return $plurals;
    }

    /** @return non-empty-array<non-empty-string, Locale> */
    public function all(): array
    {
        return $this->locales;
    }

    /** @return non-empty-list<non-empty-string> */
    public function codes(): array
    {
        return array_keys($this->locales);
    }

    public function fallback(): Locale
    {
        return $this->fallback;
    }

    public function find(mixed $code): ?Locale
    {
        return is_string($code) && isset($this->locales[$code]) ? $this->locales[$code] : null;
    }

    public function get(string $code): Locale
    {
        return $this->locales[$code] ?? $this->fallback;
    }

    public function match(string $tag): ?Locale
    {
        $tag = mb_strtolower($tag);
        if (mb_strlen($tag) > 35 || preg_match(self::TAG, $tag) !== 1) {
            return null;
        }
        $prefixes = [];
        for ($candidate = $tag; $candidate !== ''; $candidate = self::parent($candidate)) {
            $prefixes[] = $candidate;
        }
        foreach ($this->locales as $locale) {
            if (array_intersect($prefixes, $locale->exclude) !== []) {
                return null;
            }
        }
        foreach ($prefixes as $prefix) {
            foreach ($this->locales as $locale) {
                if (mb_strtolower($locale->code) === $prefix || in_array($prefix, $locale->aliases, true)) {
                    return $locale;
                }
            }
        }

        return null;
    }

    public function negotiate(?string $acceptLanguage): ?Locale
    {
        foreach (AcceptLanguage::parse($acceptLanguage) as $tag) {
            $locale = $this->match($tag);
            if ($locale !== null) {
                return $locale;
            }
        }

        return null;
    }

    private static function parent(string $tag): string
    {
        $cut = mb_strrpos($tag, '-');

        return $cut === false ? '' : mb_substr($tag, 0, $cut);
    }
}
