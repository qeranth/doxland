<?php

declare(strict_types=1);

namespace App\Support\I18n;

final readonly class Locale
{
    public const CATEGORIES = ['zero', 'one', 'two', 'few', 'many', 'other'];

    /**
     * @param  non-empty-string  $code
     * @param  non-empty-string  $native
     * @param  'ltr'|'rtl'  $dir
     * @param  non-empty-string  $lang
     * @param  list<non-empty-string>  $aliases
     * @param  list<non-empty-string>  $exclude
     * @param  non-empty-list<value-of<self::CATEGORIES>>  $plurals
     */
    public function __construct(
        public string $code,
        public string $native,
        public string $dir,
        public string $lang,
        public array $aliases,
        public array $exclude,
        public array $plurals,
    ) {}

    public function isRtl(): bool
    {
        return $this->dir === 'rtl';
    }

    public function pluralIndex(string $category): int
    {
        $index = array_search($category, $this->plurals, true);

        return is_int($index) ? $index : count($this->plurals) - 1;
    }
}
