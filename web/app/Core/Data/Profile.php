<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;
use Carbon\CarbonImmutable;

final readonly class Profile
{
    public const BIO_STATES = ['none', 'pending', 'shown', 'held', 'hidden'];

    /**
     * @param  'rich'|'elite'|null  $rank
     * @param  array{text: string, pasteId: string, updatedAt: CarbonImmutable}|null  $bio
     * @param  list<PasteMeta>  $pins
     * @param  value-of<self::BIO_STATES>|null  $bioState
     * @param  'user'|'moderator'|'admin'  $role
     * @param  array{colour: string|null, effect: string}|null  $style
     * @param  array{tag: string, name: string|null}|null  $crew
     */
    public function __construct(
        public string $userId,
        public ?string $rank,
        public ?array $bio,
        public array $pins,
        public ?string $bioState,
        public string $username = '',
        public string $role = 'user',
        public ?array $style = null,
        public ?array $crew = null,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data, ?string $username = null): self
    {
        $userId = Json::string($data, 'user_id', Json::UUID);
        $rank = Json::nullableEnum($data, 'rank', Rank::PAID);
        $bioData = array_key_exists('bio', $data) ? $data['bio'] : throw CoreUnavailable::malformed('bio');
        $bio = null;
        if ($bioData !== null) {
            $object = Json::object($data, 'bio');
            $text = Json::string($object, 'text', null, 500);
            if ($text === '' || preg_match('/[\x{0000}-\x{0008}\x{000B}-\x{001F}\x{007F}\x{202A}-\x{202E}\x{2066}-\x{2069}]/u', $text) === 1) {
                throw CoreUnavailable::malformed('bio');
            }
            $bio = ['text' => $text, 'pasteId' => Json::string($object, 'paste_id', Json::PASTE_ID), 'updatedAt' => Json::time($object, 'updated_at')];
        }
        $pins = PasteMeta::listFrom(Json::list($data, 'pins'));
        $bioState = array_key_exists('bio_state', $data) ? Json::enum($data, 'bio_state', self::BIO_STATES) : null;
        $insider = $bioState !== null;
        if (count($pins) > 5 || ($pins !== [] && $rank !== 'elite') || ($bio !== null && ($insider ? $bioState === 'none' : $rank !== 'elite'))) {
            throw CoreUnavailable::malformed('profile');
        }
        foreach ($pins as $pin) {
            if ($pin->ownerId !== $userId || $pin->purpose !== null) {
                throw CoreUnavailable::malformed('pins');
            }
        }

        $ref = $username === null ? null : (UserRef::member($data, 'user_ref', $username, $rank) ?? UserRef::plain($username, $rank));
        $crew = null;
        if (($data['crew'] ?? null) !== null) {
            $object = Json::object($data, 'crew');
            Json::exact($object, ['tag', 'name'], 'crew');
            $crew = ['tag' => Json::string($object, 'tag', UserRef::CREW_TAG), 'name' => Json::nullableString($object, 'name', null, 40)];
            if ($ref !== null && $ref->crewTag() !== $crew['tag']) {
                throw CoreUnavailable::malformed('crew');
            }
        }

        $refCrew = $ref?->crewTag();

        return new self($userId, $rank, $bio, $pins, $bioState, $username ?? '', $ref->role ?? 'user', $ref?->style, $crew ?? ($refCrew === null ? null : ['tag' => $refCrew, 'name' => null]));
    }

    /** @return array{text: string, pasteId: string, updatedAt: CarbonImmutable}|null */
    public function publicBio(bool $banned): ?array
    {
        if ($this->bioState === null) {
            return $this->bio;
        }

        return $this->bioState === 'shown' && $this->rank === 'elite' && ! $banned ? $this->bio : null;
    }
}
