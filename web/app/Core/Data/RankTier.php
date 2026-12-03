<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;

final readonly class RankTier
{
    public const TIERS = ['guest', 'user', 'rich', 'elite'];

    public const EXPIRIES = ['never', '10m', '1h', '1d', '1w', '1M', '1y'];

    public const API_CLASSES = ['paste_create', 'paste_read', 'list', 'search', 'paste_edit'];

    public const MAX_CONTENT_BYTES = 2_097_152;

    /**
     * @param  'guest'|'user'|'rich'|'elite'  $tier
     * @param  list<value-of<self::EXPIRIES>>  $expiries
     * @param  value-of<self::EXPIRIES>  $defaultExpiry
     * @param  array{q: int, w: int, b: int}  $pasteCreate
     * @param  array<value-of<self::API_CLASSES>, array{q: int, w: int, b: int}>|null  $api
     */
    public function __construct(
        public string $tier,
        public int $contentBytes,
        public array $expiries,
        public string $defaultExpiry,
        public bool $pow,
        public array $pasteCreate,
        public int $revisions,
        public int $collections,
        public int $collectionItems,
        public ?array $api,
        public int $bioChars,
        public int $pins,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        $tier = Json::enum($data, 'tier', self::TIERS);
        $expiries = [];
        foreach (Json::list($data, 'expiries') as $expiry) {
            $known = Json::enum(['expiry' => $expiry], 'expiry', self::EXPIRIES);
            if (in_array($known, $expiries, true)) {
                throw CoreUnavailable::malformed('expiries');
            }
            $expiries[] = $known;
        }
        $default = Json::enum($data, 'default_expiry', self::EXPIRIES);
        $apiData = $data['api'] ?? null;
        $api = null;
        if ($apiData !== null) {
            $object = Json::object($data, 'api');
            $api = [];
            foreach (self::API_CLASSES as $class) {
                $api[$class] = self::quota($object, $class);
            }
        }
        if ($expiries === [] || ! in_array($default, $expiries, true) || ($tier === 'guest') !== ($api === null)) {
            throw CoreUnavailable::malformed('tier');
        }

        return new self(
            $tier,
            Json::int($data, 'content_bytes', 1, self::MAX_CONTENT_BYTES),
            $expiries,
            $default,
            Json::enum($data, 'pow', ['required', 'none']) === 'required',
            self::quota($data, 'paste_create'),
            Json::int($data, 'revisions', 0, PasteMeta::MAX_REVISION),
            Json::int($data, 'collections', 0, 100),
            Json::int($data, 'collection_items', 0, 500),
            $api,
            Json::int($data, 'bio_chars', 0, 500),
            Json::int($data, 'pins', 0, 5),
        );
    }

    /**
     * @param  array<array-key, mixed>  $data
     * @return list<self>
     */
    public static function listFrom(array $data): array
    {
        $tiers = array_map(static fn (mixed $item): self => self::fromArray(Json::asObject($item, 'tier')), Json::list($data, 'tiers'));
        if (array_map(static fn (self $tier): string => $tier->tier, $tiers) !== self::TIERS) {
            throw CoreUnavailable::malformed('tiers');
        }

        return $tiers;
    }

    /**
     * @param  array<array-key, mixed>  $data
     * @return array{q: int, w: int, b: int}
     */
    private static function quota(array $data, string $key): array
    {
        $quota = Json::object($data, $key);

        return [
            'q' => Json::int($quota, 'q', 1, 1_000_000),
            'w' => Json::int($quota, 'w', 1, 86_400),
            'b' => Json::int($quota, 'b', 1, 1_000_000),
        ];
    }
}
