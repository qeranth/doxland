<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;

final readonly class SearchPage
{
    public const MAX_ITEMS = 50;

    /**
     * @param  list<SearchHit>  $hits
     * @param  'fts'|'fuzzy'  $mode
     */
    public function __construct(
        public string $query,
        public array $hits,
        public ?string $next,
        public string $mode,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        $items = Json::list($data, 'items');
        if (count($items) > self::MAX_ITEMS) {
            throw CoreUnavailable::malformed('items');
        }

        return new self(
            Json::string($data, 'query', null, 100),
            SearchHit::listFrom($items),
            Json::nullableString($data, 'next', Json::CURSOR),
            Json::enum($data, 'mode', SearchHit::MODES),
        );
    }

    /** @return Page<PasteMeta> */
    public function pastes(): Page
    {
        return new Page(array_map(static fn (SearchHit $hit): PasteMeta => $hit->paste, $this->hits), $this->next);
    }

    /** @return array<string, Snippet> */
    public function snippets(): array
    {
        $snippets = [];
        foreach ($this->hits as $hit) {
            if ($hit->snippet !== null) {
                $snippets[$hit->paste->id] = $hit->snippet;
            }
        }

        return $snippets;
    }
}
