<?php

declare(strict_types=1);

namespace App\Support\Feed;

use Carbon\CarbonImmutable;

final readonly class FeedEntry
{
    public function __construct(
        public string $id,
        public string $title,
        public string $url,
        public CarbonImmutable $published,
        public CarbonImmutable $updated,
        public string $author,
        public ?string $authorUrl,
        public string $category,
        public string $categoryLabel,
        public string $summary,
        public ?string $kind = null,
        public ?string $kindLabel = null,
    ) {}
}
