<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;

final readonly class ConversationWith
{
    public const STATES = ['ready', 'waiting'];

    public const FIRST = ['request', 'direct'];

    /**
     * @param  array{conv: string, state: 'request'|'open'|'declined'|'closed', muted: bool, unread: bool, mine: bool}|null  $conv
     * @param  'ready'|'waiting'  $state
     * @param  'request'|'direct'|null  $first
     */
    public function __construct(
        public UserRef $with,
        public string $userId,
        public ?array $conv,
        public bool $canSend,
        public string $state = 'ready',
        public ?string $first = null,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data, string $username): self
    {
        $withState = array_key_exists('state', $data);
        Json::exact($data, $withState ? ['with', 'user_id', 'conv', 'can_send', 'state', 'first'] : ['with', 'user_id', 'conv', 'can_send'], 'conversation');
        $state = $withState ? Json::enum($data, 'state', self::STATES) : 'ready';
        $first = $withState ? Json::nullableEnum($data, 'first', self::FIRST) : null;
        $with = UserRef::fromArray(Json::object($data, 'with'));
        if ($with->username !== $username) {
            throw CoreUnavailable::malformed('with');
        }
        $conv = null;
        if ($data['conv'] !== null) {
            $raw = Json::object($data, 'conv');
            Json::exact($raw, ['conv', 'state', 'muted', 'unread', 'mine'], 'conv');
            $conv = [
                'conv' => Json::string($raw, 'conv', Json::UUID),
                'state' => Json::enum($raw, 'state', Conversation::STATES),
                'muted' => Json::bool($raw, 'muted'),
                'unread' => Json::bool($raw, 'unread'),
                'mine' => Json::bool($raw, 'mine'),
            ];
        }

        return new self($with, Json::string($data, 'user_id', Json::UUID), $conv, Json::bool($data, 'can_send'), $state, $first);
    }
}
