<?php

declare(strict_types=1);

namespace App\Support\I18n;

final readonly class BotCatalogResult
{
    /**
     * @param  array{fallback: list<string>, locales: array<string, array<string, string>>, native: array<string, string>, v: int}|null  $document
     * @param  list<string>  $issues
     */
    public function __construct(
        public ?array $document,
        public array $issues,
    ) {}
}
