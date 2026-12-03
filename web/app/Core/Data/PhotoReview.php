<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;
use Carbon\CarbonImmutable;

final readonly class PhotoReview
{
    /**
     * @param  'pending'|'review'|'public'|'blocked'|'removed'  $state
     * @param  'document'|'personal_data'|null  $holdReason
     * @param  list<'thumb'|'medium'|'display'|'full'>  $variants
     */
    public function __construct(
        public PasteMeta $paste,
        public string $att,
        public int $position,
        public string $state,
        public ?string $holdReason,
        public int $width,
        public int $height,
        public string $alt,
        public array $variants,
        public CarbonImmutable $createdAt,
        public int $reports,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        Json::exact($data, ['paste', 'att', 'position', 'state', 'hold_reason', 'w', 'h', 'alt', 'variants', 'created_at', 'reports'], 'photo_review');
        $paste = PasteMeta::fromArray(Json::object($data, 'paste'));
        $state = Json::enum($data, 'state', PhotoSet::STATES);
        $hold = Json::nullableEnum($data, 'hold_reason', PhotoSet::HOLD_REASONS);
        $variants = [];
        foreach (Json::list($data, 'variants') as $variant) {
            $known = match ($variant) {
                'thumb' => 'thumb',
                'medium' => 'medium',
                'display' => 'display',
                'full' => 'full',
                default => throw CoreUnavailable::malformed('variants'),
            };
            if (in_array($known, $variants, true)) {
                throw CoreUnavailable::malformed('variants');
            }
            $variants[] = $known;
        }
        $closed = in_array($state, ['blocked', 'removed'], true);
        if (($closed ? $variants !== [] : ! in_array('display', $variants, true)) || ($state === 'review') !== ($hold !== null) || $paste->isProtected()) {
            throw CoreUnavailable::malformed('photo_review');
        }

        return new self(
            $paste,
            Json::string($data, 'att', PhotoSet::ATT),
            Json::int($data, 'position', 0, PhotoSet::MAX - 1),
            $state,
            $hold,
            Json::int($data, 'w', 1, 16384),
            Json::int($data, 'h', 1, 16384),
            Json::string($data, 'alt', null, PhotoSet::ALT_MAX_CHARS),
            $variants,
            Json::time($data, 'created_at'),
            Json::int($data, 'reports', 0, 1_000_000),
        );
    }

    /**
     * @param  list<mixed>  $items
     * @return list<self>
     */
    public static function listFrom(array $items): array
    {
        if (count($items) > 50) {
            throw CoreUnavailable::malformed('items');
        }

        return array_map(static fn (mixed $item): self => self::fromArray(Json::asObject($item, 'photo_review')), $items);
    }
}
