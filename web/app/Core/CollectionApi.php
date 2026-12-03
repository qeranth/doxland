<?php

declare(strict_types=1);

namespace App\Core;

use App\Core\Data\Collection;
use App\Core\Data\CollectionItem;
use App\Core\Data\CollectionPage;
use App\Core\Data\Json;
use App\Core\Data\Page;
use InvalidArgumentException;

final readonly class CollectionApi
{
    public const PAGE_SIZE = 50;

    public const PICKER_SIZE = 100;

    public function __construct(private CoreClient $core) {}

    public function page(Actor $actor, string $id, int $page): CollectionPage
    {
        if ($page < 1 || $page > CollectionPage::MAX_PAGES) {
            throw CoreFailure::notFound();
        }
        $response = $this->core->get('/collections/'.Ids::paste($id), ['page' => $page], $actor);
        if ($response->status === 400) {
            throw CoreFailure::notFound();
        }
        $parsed = CollectionPage::fromArray($this->read($response), $page);
        if ($parsed->collection->id !== $id) {
            throw CoreUnavailable::malformed('collection');
        }
        if ($page > $parsed->pages) {
            throw CoreFailure::notFound();
        }

        return $parsed;
    }

    /** @return Page<Collection> */
    public function own(Actor $actor, ?string $after, ?string $containing = null, int $limit = self::PAGE_SIZE): Page
    {
        $query = ['limit' => $limit] + ($after === null ? [] : ['after' => $after]) + ($containing === null ? [] : ['paste_id' => $containing]);
        $page = Page::fromArray($this->read($this->core->get('/account/collections', $query, $actor)), Collection::listFrom(...));
        foreach ($page->items as $collection) {
            if ($collection->ownerId !== $actor->userId || ($containing !== null && $collection->contains === null)) {
                throw CoreUnavailable::malformed('collection');
            }
        }

        return $page;
    }

    /** @return Page<Collection> */
    public function ofUser(Actor $actor, string $userId, ?string $after): Page
    {
        $query = ['limit' => self::PAGE_SIZE] + ($after === null ? [] : ['after' => $after]);
        $page = Page::fromArray($this->read($this->core->get('/users/'.Ids::uuid($userId).'/collections', $query, $actor)), Collection::listFrom(...));
        foreach ($page->items as $collection) {
            if ($collection->ownerId !== $userId) {
                throw CoreUnavailable::malformed('collection');
            }
        }

        return $page;
    }

    public function create(Actor $actor, string $title, string $description, string $visibility): CoreResponse
    {
        return $this->core->post('/collections', ['title' => $title, 'description' => $description, 'visibility' => $visibility], $actor);
    }

    public function update(Actor $actor, string $id, string $title, string $description, string $visibility): CoreResponse
    {
        if (! in_array($visibility, Collection::VISIBILITIES, true)) {
            throw new InvalidArgumentException('Unknown collection visibility.');
        }

        return $this->core->post('/collections/'.Ids::paste($id).'/update', ['title' => $title, 'description' => $description, 'visibility' => $visibility], $actor);
    }

    public function delete(Actor $actor, string $id): CoreResponse
    {
        return $this->core->post('/collections/'.Ids::paste($id).'/delete', [], $actor);
    }

    public function add(Actor $actor, string $id, string $pasteId, string $note): CoreResponse
    {
        if (mb_strlen($note) > Collection::NOTE_MAX) {
            throw new InvalidArgumentException('A collection note has at most 200 characters.');
        }

        return $this->core->post('/collections/'.Ids::paste($id).'/items', ['paste_id' => Ids::paste($pasteId), 'note' => $note], $actor);
    }

    public function move(Actor $actor, string $id, string $pasteId, int $position): CoreResponse
    {
        if ($position < 1 || $position > Collection::MAX_ITEMS) {
            throw new InvalidArgumentException('A collection position is 1 to 500.');
        }

        return $this->core->post('/collections/'.Ids::paste($id).'/items/'.Ids::paste($pasteId).'/move', ['position' => $position], $actor);
    }

    public function remove(Actor $actor, string $id, string $pasteId): CoreResponse
    {
        return $this->core->post('/collections/'.Ids::paste($id).'/items/'.Ids::paste($pasteId).'/remove', [], $actor);
    }

    public static function created(CoreResponse $response): Collection
    {
        return Collection::fromArray(Json::object($response->json, 'collection'));
    }

    public static function item(CoreResponse $response): CollectionItem
    {
        return CollectionItem::fromArray(Json::object($response->json, 'item'));
    }

    /** @return array<string, mixed> */
    private function read(CoreResponse $response): array
    {
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }

        return $response->json;
    }
}
