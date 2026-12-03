<?php

declare(strict_types=1);

namespace App\Support\I18n;

use Illuminate\Translation\Translator;

final class ClientCatalog
{
    public const GROUP = 'client';

    public function __construct(
        private readonly Locales $locales,
        private readonly Translator $translator,
    ) {}

    /** @return array{locale: string, plurals: list<string>, messages: array<string, string|array<string, string>>} */
    public function forLocale(string $code): array
    {
        $locale = $this->locales->get($code);
        $fallback = $this->locales->fallback();
        $source = $this->group($fallback->code);
        $own = $locale->code === $fallback->code ? $source : $this->group($locale->code);
        $messages = [];
        foreach ($source as $key => $sourceText) {
            $translated = $own[$key] ?? null;
            [$text, $owner] = $translated !== null ? [$translated, $locale] : [$sourceText, $fallback];
            $messages[$key] = str_contains($sourceText, '|') ? self::forms($text, $owner) : $text;
        }

        return ['locale' => $locale->lang, 'plurals' => $locale->plurals, 'messages' => $messages];
    }

    /** @return array<string, string> */
    private function group(string $locale): array
    {
        $lines = $this->translator->get(self::GROUP, [], $locale, false);
        if (! is_array($lines)) {
            return [];
        }
        $flat = [];
        foreach ($lines as $key => $value) {
            if (is_string($key) && is_string($value) && preg_match('/\A[A-Za-z][A-Za-z0-9]{0,63}\z/', $key) === 1) {
                $flat[$key] = $value;
            }
        }

        return $flat;
    }

    /** @return array<string, string> */
    private static function forms(string $text, Locale $owner): array
    {
        $forms = explode('|', $text);
        $mapped = [];
        foreach ($owner->plurals as $index => $category) {
            $mapped[$category] = trim($forms[$index] ?? $forms[count($forms) - 1]);
        }
        $mapped['other'] ??= trim($forms[count($forms) - 1]);

        return $mapped;
    }
}
