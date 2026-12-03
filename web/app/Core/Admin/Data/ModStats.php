<?php

declare(strict_types=1);

namespace App\Core\Admin\Data;

use App\Core\Data\Json;

final readonly class ModStats
{
    public function __construct(
        public int $activePastes,
        public int $pastesLast24h,
        public int $hiddenPastes,
        public int $removedPastes,
        public int $openReports,
        public int $openFlags,
        public int $activeBans,
        public int $blockedHashes,
        public ?int $openAppeals = null,
        public ?int $hiddenCollections = null,
        public ?int $channelRestrictions = null,
        public ?int $heldPhotos = null,
        public ?int $hiddenCrews = null,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        return new self(
            activePastes: Json::int($data, 'active_pastes'),
            pastesLast24h: Json::int($data, 'pastes_last_24h'),
            hiddenPastes: Json::int($data, 'hidden_pastes'),
            removedPastes: Json::int($data, 'removed_pastes'),
            openReports: Json::int($data, 'open_reports'),
            openFlags: Json::int($data, 'open_flags'),
            activeBans: Json::int($data, 'active_bans'),
            blockedHashes: Json::int($data, 'blocked_hashes'),
            openAppeals: array_key_exists('open_appeals', $data) ? Json::int($data, 'open_appeals') : null,
            hiddenCollections: array_key_exists('hidden_collections', $data) ? Json::int($data, 'hidden_collections') : null,
            channelRestrictions: array_key_exists('channel_restrictions', $data) ? Json::int($data, 'channel_restrictions') : null,
            heldPhotos: array_key_exists('held_photos', $data) ? Json::int($data, 'held_photos') : null,
            hiddenCrews: array_key_exists('hidden_crews', $data) ? Json::int($data, 'hidden_crews') : null,
        );
    }
}
