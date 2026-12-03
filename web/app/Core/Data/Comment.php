<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;
use Carbon\CarbonImmutable;

final readonly class Comment
{
    public const ENVELOPE = '/\A[A-Za-z0-9_-]{491,11072}\z/';

    public const ENVELOPE_MAX = 11_072;

    public const MAX_DEPTH = 3;

    public const MAX_MENTIONS = 32;

    /**
     * @param  'visible'|'hidden'  $status
     * @param  'rich'|'elite'|null  $authorRank
     * @param  list<string>  $mentions
     */
    public function __construct(
        public string $id,
        public string $pasteId,
        public string $authorId,
        public string $authorName,
        public string $body,
        public string $status,
        public CarbonImmutable $createdAt,
        public ?string $envelope = null,
        public ?string $authorRank = null,
        public ?string $parentId = null,
        public ?string $rootId = null,
        public int $depth = 0,
        public array $mentions = [],
        public ?Reactions $reactions = null,
        public bool $blocked = false,
        public ?UserRef $authorRef = null,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        $envelope = array_key_exists('envelope', $data) ? Json::nullableString($data, 'envelope', self::ENVELOPE, self::ENVELOPE_MAX) : null;
        $body = Json::string($data, 'body', null, 2000);
        if (($envelope === null) === ($body === '')) {
            throw CoreUnavailable::malformed('body');
        }

        $depth = array_key_exists('depth', $data) ? Json::int($data, 'depth', 0, self::MAX_DEPTH) : 0;
        $parentId = array_key_exists('parent_id', $data) ? Json::nullableString($data, 'parent_id', Json::UUID) : null;
        $rootId = array_key_exists('root_id', $data) ? Json::nullableString($data, 'root_id', Json::UUID) : null;
        if (($depth === 0) !== ($rootId === null) || ($parentId !== null && $rootId === null)) {
            throw CoreUnavailable::malformed('depth');
        }
        $mentions = [];
        if (array_key_exists('mentions', $data)) {
            $names = Json::list($data, 'mentions');
            if (count($names) > self::MAX_MENTIONS || ($envelope !== null && $names !== [])) {
                throw CoreUnavailable::malformed('mentions');
            }
            foreach ($names as $name) {
                if (! is_string($name) || preg_match(Json::USERNAME, $name) !== 1) {
                    throw CoreUnavailable::malformed('mentions');
                }
                $mentions[$name] = $name;
            }
        }
        $reactions = array_key_exists('reactions', $data) && $data['reactions'] !== null ? Reactions::fromArray(Json::object($data, 'reactions')) : null;
        $authorName = Json::string($data, 'author_name', Json::USERNAME);
        $authorRank = Rank::optional($data, 'author_rank');
        if ($reactions !== null && $envelope !== null && $reactions->counts !== []) {
            throw CoreUnavailable::malformed('reactions');
        }

        return new self(
            id: Json::string($data, 'id', Json::UUID),
            pasteId: Json::string($data, 'paste_id', Json::PASTE_ID),
            authorId: Json::string($data, 'author_id', Json::UUID),
            authorName: $authorName,
            body: $body,
            status: Json::enum($data, 'status', ['visible', 'hidden']),
            createdAt: Json::time($data, 'created_at'),
            envelope: $envelope,
            authorRank: $authorRank,
            parentId: $parentId,
            rootId: $rootId,
            depth: $depth,
            mentions: array_values($mentions),
            reactions: $reactions,
            blocked: array_key_exists('blocked', $data) && Json::bool($data, 'blocked'),
            authorRef: UserRef::member($data, 'author_ref', $authorName, $authorRank),
        );
    }

    /**
     * @param  list<mixed>  $items
     * @return list<self>
     */
    public static function listFrom(array $items): array
    {
        return array_map(static fn (mixed $item): self => self::fromArray(Json::asObject($item, 'comment')), $items);
    }

    public function encrypted(): bool
    {
        return $this->envelope !== null;
    }

    public function thread(): string
    {
        return $this->rootId ?? $this->id;
    }
}
