<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;

final readonly class CollectionPage
{
    public const PER_PAGE = 50;

    public const MAX_PAGES = 10;

    public bool $isOwner;

    public bool $isStaff;

    public bool $canReport;

    /** @param list<CollectionItem> $items */
    public function __construct(
        public Collection $collection,
        public CollectionViewer $viewer,
        public array $items,
        public int $page,
        public int $pages,
    ) {
        $this->isOwner = $viewer->isOwner;
        $this->isStaff = $viewer->isStaff;
        $this->canReport = $viewer->canReport;
    }

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data, int $page): self
    {
        $collection = Collection::fromArray(Json::object($data, 'collection'));
        $viewer = CollectionViewer::fromArray(Json::object($data, 'viewer'));
        $items = Json::list($data, 'items');
        if (count($items) > self::PER_PAGE || Json::int($data, 'page', 1, self::MAX_PAGES) !== $page) {
            throw CoreUnavailable::malformed('items');
        }
        $parsed = CollectionItem::listFrom($items);
        foreach ($parsed as $item) {
            if ($item->paste === null && ! $viewer->isOwner && ! $viewer->isStaff) {
                throw CoreUnavailable::malformed('paste');
            }
        }

        return new self(
            $collection,
            $viewer,
            $parsed,
            $page,
            Json::int($data, 'pages', 1, self::MAX_PAGES),
        );
    }

    /** @param array<array-key, mixed> $data */
    public static function staffFromArray(array $data, int $page): self
    {
        $collection = Collection::fromArray(Json::object($data, 'collection'));
        $items = Json::list($data, 'items');
        if (count($items) > self::PER_PAGE) {
            throw CoreUnavailable::malformed('items');
        }
        $pages = array_key_exists('pages', $data) ? Json::int($data, 'pages', 1, self::MAX_PAGES) : max(1, (int) ceil($collection->items / self::PER_PAGE));

        return new self($collection, new CollectionViewer(false, true, false), CollectionItem::listFrom($items), $page, min(self::MAX_PAGES, $pages));
    }
}
