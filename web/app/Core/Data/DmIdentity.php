<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;

final readonly class DmIdentity
{
    public const MAX_DEVICES = 5;

    public const DAY = '/\A20[0-9]{2}-[01][0-9]-[0-3][0-9]\z/';

    /** @param list<array{device: string, added_day: string, last_fetch_day: string|null}> $devices */
    public function __construct(
        public int $aikVersion,
        public int $rosterVersion,
        public array $devices,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        Json::exact($data, ['aik_version', 'roster_version', 'dxid', 'aki1', 'roster', 'devices', 'previous'], 'identity');
        $raw = Json::list($data, 'devices');
        if (count($raw) > self::MAX_DEVICES) {
            throw CoreUnavailable::malformed('devices');
        }
        $devices = [];
        $seen = [];
        foreach ($raw as $entry) {
            $device = Json::asObject($entry, 'device');
            Json::exact($device, ['device', 'added_day', 'last_fetch_day', 'one_time_keys', 'fallback_day'], 'device');
            Json::int($device, 'one_time_keys', 0, 1_000_000);
            Json::string($device, 'fallback_day', self::DAY);
            $id = Json::string($device, 'device', Json::UUID);
            if (isset($seen[$id])) {
                throw CoreUnavailable::malformed('devices');
            }
            $seen[$id] = true;
            $devices[] = [
                'device' => $id,
                'added_day' => Json::string($device, 'added_day', self::DAY),
                'last_fetch_day' => Json::nullableString($device, 'last_fetch_day', self::DAY),
            ];
        }

        return new self(Json::int($data, 'aik_version', 1, 2_147_483_647), Json::int($data, 'roster_version', 0, 2_147_483_647), $devices);
    }
}
