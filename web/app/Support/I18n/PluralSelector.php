<?php

declare(strict_types=1);

namespace App\Support\I18n;

use Illuminate\Translation\MessageSelector;
use MessageFormatter;

final class PluralSelector extends MessageSelector
{
    private const PATTERN = '{n,plural,zero{zero}one{one}two{two}few{few}many{many}other{other}}';

    /** @var array<string, MessageFormatter|false> */
    private array $formatters = [];

    public function __construct(private readonly Locales $locales) {}

    public function category(string $locale, int|float $number): string
    {
        if (! is_finite((float) $number)) {
            return 'other';
        }
        $formatter = $this->formatters[$locale] ??= self::formatter($locale);
        if ($formatter === false) {
            return 'other';
        }
        $category = $formatter->format(['n' => abs($number)]);

        return is_string($category) && in_array($category, Locale::CATEGORIES, true) ? $category : 'other';
    }

    /**
     * @param  string  $locale
     */
    public function getPluralIndex($locale, $number): int
    {
        $known = $this->locales->find($locale);
        if ($known === null) {
            return parent::getPluralIndex($locale, $number);
        }
        $value = is_int($number) || is_float($number) ? $number : (is_numeric($number) ? (float) $number : 0);

        return $known->pluralIndex($this->category($known->code, $value));
    }

    private static function formatter(string $locale): MessageFormatter|false
    {
        try {
            $formatter = MessageFormatter::create(str_replace('-', '_', $locale), self::PATTERN);
        } catch (\Throwable) {
            return false;
        }

        return $formatter instanceof MessageFormatter ? $formatter : false;
    }
}
