<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;
use Carbon\CarbonImmutable;

final readonly class AccountCrew
{
    /**
     * @param  array{tag: string, name: string|null, role: 'owner'|'admin'|'member'}|null  $crew
     * @param  list<array{tag: string, name: string|null, by: UserRef, expires_at: CarbonImmutable}>  $invites
     * @param  array{tag: string, name: string|null, expires_at: CarbonImmutable}|null  $request
     */
    public function __construct(
        public ?array $crew,
        public array $invites,
        public ?array $request,
        public bool $invitesEnabled,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        Json::exact($data, ['crew', 'invites', 'request', 'invites_enabled'], 'account_crew');
        $crew = null;
        if ($data['crew'] !== null) {
            $raw = Json::object($data, 'crew');
            Json::exact($raw, ['tag', 'name', 'role'], 'crew');
            $crew = ['tag' => Json::string($raw, 'tag', UserRef::CREW_TAG), 'name' => Json::nullableString($raw, 'name', null, Crew::NAME_MAX), 'role' => Json::enum($raw, 'role', Crew::ROLES)];
        }
        $invites = [];
        $list = Json::list($data, 'invites');
        if (count($list) > 50) {
            throw CoreUnavailable::malformed('invites');
        }
        foreach ($list as $entry) {
            $raw = Json::asObject($entry, 'invite');
            Json::exact($raw, ['crew', 'by', 'expires_at'], 'invite');
            [$tag, $name] = self::crewName(Json::object($raw, 'crew'));
            $invites[] = ['tag' => $tag, 'name' => $name, 'by' => UserRef::fromArray(Json::object($raw, 'by')), 'expires_at' => Json::time($raw, 'expires_at')];
        }
        $request = null;
        if ($data['request'] !== null) {
            $raw = Json::object($data, 'request');
            Json::exact($raw, ['crew', 'expires_at'], 'request');
            [$tag, $name] = self::crewName(Json::object($raw, 'crew'));
            $request = ['tag' => $tag, 'name' => $name, 'expires_at' => Json::time($raw, 'expires_at')];
        }
        if ($crew !== null && ($invites !== [] || $request !== null)) {
            throw CoreUnavailable::malformed('account_crew');
        }

        return new self($crew, $invites, $request, Json::bool($data, 'invites_enabled'));
    }

    /**
     * @param  array<array-key, mixed>  $data
     * @return array{0: string, 1: string|null}
     */
    private static function crewName(array $data): array
    {
        Json::exact($data, ['tag', 'name'], 'crew');

        return [Json::string($data, 'tag', UserRef::CREW_TAG), Json::nullableString($data, 'name', null, Crew::NAME_MAX)];
    }
}
