<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;
use Carbon\CarbonImmutable;

final readonly class Note
{
    public const TARGETS = ['paste', 'user', 'collection'];

    public const BODY_MAX = 2000;

    /** @param 'paste'|'user'|'collection' $targetType */
    public function __construct(
        public string $id,
        public string $targetType,
        public string $targetId,
        public string $authorId,
        public string $authorName,
        public string $body,
        public CarbonImmutable $createdAt,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        $type = Json::enum($data, 'target_type', self::TARGETS);
        $body = Json::string($data, 'body', null, self::BODY_MAX);
        if ($body === '') {
            throw CoreUnavailable::malformed('body');
        }

        return new self(
            id: Json::string($data, 'id', Json::UUID),
            targetType: $type,
            targetId: Json::string($data, 'target_id', $type === 'user' ? Json::UUID : Json::PASTE_ID),
            authorId: Json::string($data, 'author_id', Json::UUID),
            authorName: Json::string($data, 'author_name', Json::USERNAME),
            body: $body,
            createdAt: Json::time($data, 'created_at'),
        );
    }

    /**
     * @param  list<mixed>  $items
     * @return list<self>
     */
    public static function listFrom(array $items): array
    {
        return array_map(static fn (mixed $item): self => self::fromArray(Json::asObject($item, 'note')), $items);
    }
}
