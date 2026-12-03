<?php

declare(strict_types=1);

namespace App\Telegram;

use App\Core\Actor;
use App\Core\CoreFailure;
use App\Core\CoreResponse;
use App\Support\Internal\Reader;
use App\Support\Internal\ServiceAuditEntry;
use App\Support\Internal\ServiceClient;
use App\Support\Internal\ServiceRefusal;
use App\Telegram\Data\TgAnnouncement;
use App\Telegram\Data\TgLink;
use App\Telegram\Data\TgLinkToken;
use App\Telegram\Data\TgStatus;
use Illuminate\Support\Facades\Log;
use InvalidArgumentException;

final class TgClient
{
    public const PAGE_SIZE = 50;

    public const FIELD_KEY = '/\A[a-z_]{1,32}\z/';

    public const MAX_FIELDS = 10;

    public const MAX_FIELD_BYTES = 512;

    private const REFUSABLE = [400, 409, 422, 429];

    public function __construct(
        private readonly ServiceClient $client,
        public readonly string $botUsername,
        public readonly string $channelUsername,
    ) {
        if ($client->service !== 'tg') {
            throw new InvalidArgumentException('TgClient needs the tg service client.');
        }
    }

    public function issueLinkToken(Actor $actor): TgLinkToken
    {
        $response = $this->expect($this->client->post('/links/tokens', [], $actor), [201], ['already_linked', 'rate_limited']);

        return TgLinkToken::from(Reader::tg($response->json, 'token'), $this->botUsername);
    }

    public function link(Actor $actor, string $userId): TgLink
    {
        return TgLink::from(Reader::tg($this->expect($this->client->get('/links/'.self::uuid($userId), [], $actor), [200], [])->json, 'link'));
    }

    public function unlink(Actor $actor, string $userId, ?string $reason): void
    {
        $this->expect($this->client->post('/links/'.self::uuid($userId).'/unlink', ['reason' => $reason], $actor), [204], ['not_linked'], 'not_linked');
    }

    public function setHidden(Actor $actor, string $userId, bool $hidden): TgLink
    {
        $response = $this->expect($this->client->post('/links/'.self::uuid($userId).'/visibility', ['hidden' => $hidden], $actor), [200], ['not_linked'], 'not_linked');

        return TgLink::from(Reader::tg($response->json, 'link'));
    }

    /** @param array<string, string> $fields */
    public function widget(Actor $actor, array $fields): TgLink
    {
        if ($fields === [] || count($fields) > self::MAX_FIELDS) {
            throw new InvalidArgumentException('Invalid widget fields.');
        }
        foreach ($fields as $key => $value) {
            if (preg_match(self::FIELD_KEY, $key) !== 1 || mb_strlen($value, '8bit') > self::MAX_FIELD_BYTES) {
                throw new InvalidArgumentException('Invalid widget fields.');
            }
        }
        $response = $this->expect(
            $this->client->post('/links/widget', ['fields' => $fields], $actor),
            [200],
            ['already_linked', 'telegram_taken', 'widget_invalid'],
        );

        return TgLink::from(Reader::tg($response->json, 'link'));
    }

    /** @return array{items: list<TgAnnouncement>, next: string|null} */
    public function announcements(Actor $actor, ?string $state, ?string $after): array
    {
        $query = ['limit' => self::PAGE_SIZE];
        if ($state !== null) {
            if (! in_array($state, TgAnnouncement::STATES, true)) {
                throw CoreFailure::notFound();
            }
            $query['state'] = $state;
        }
        if ($after !== null) {
            if (preg_match(Reader::CURSOR, $after) !== 1) {
                throw CoreFailure::notFound();
            }
            $query['after'] = $after;
        }
        $response = $this->client->get('/channel/announcements', $query, $actor);
        if ($response->status === 400 && $response->errorCode() === 'invalid_cursor') {
            throw CoreFailure::notFound();
        }
        $r = Reader::tg($this->expect($response, [200], [])->json, 'announcements')->require(['items', 'next']);
        $channel = $this->channelUsername;

        return [
            'items' => array_map(static fn (Reader $item): TgAnnouncement => TgAnnouncement::from($item, $channel), $r->objects('items', 100)),
            'next' => $r->nullableString('next', Reader::CURSOR, 200),
        ];
    }

    public function announcement(Actor $actor, string $pasteId): ?TgAnnouncement
    {
        if (preg_match('/\A[0-9A-Za-z]{12}\z/', $pasteId) !== 1) {
            throw CoreFailure::notFound();
        }
        $response = $this->client->get('/channel/announcements/'.$pasteId, [], $actor);
        if ($response->status === 404) {
            return null;
        }
        $announcement = TgAnnouncement::from(Reader::tg($this->expect($response, [200], [])->json, 'announcement'), $this->channelUsername);
        if ($announcement->pasteId !== $pasteId) {
            throw TgUnavailable::malformed('paste_id');
        }

        return $announcement;
    }

    public function status(Actor $actor): TgStatus
    {
        return TgStatus::from(Reader::tg($this->expect($this->client->get('/status', [], $actor), [200], [])->json, 'status'));
    }

    public function erase(Actor $actor, string $userId): void
    {
        $this->expect($this->client->post('/users/'.self::uuid($userId).'/erase', [], $actor), [204], []);
    }

    /** @return array{items: list<ServiceAuditEntry>, next_before: int|null} */
    public function audit(Actor $actor, ?int $before): array
    {
        $query = ['limit' => self::PAGE_SIZE];
        if ($before !== null) {
            $query['before'] = $before;
        }

        return ServiceAuditEntry::page(
            Reader::tg($this->expect($this->client->get('/audit', $query, $actor), [200], [])->json, 'audit'),
            ServiceAuditEntry::TG_ACTORS,
            ServiceAuditEntry::TG_TARGETS,
        );
    }

    /** @return array{ok: bool, checked: int, first_bad_seq: int|null} */
    public function verifyAudit(Actor $actor): array
    {
        return ServiceAuditEntry::verification(Reader::tg($this->expect($this->client->post('/audit/verify', [], $actor), [200], [])->json, 'audit'));
    }

    public function channelUrl(): string
    {
        return 'https://t.me/'.$this->channelUsername;
    }

    /**
     * @param  list<int>  $success
     * @param  list<string>  $refusals
     */
    private function expect(CoreResponse $response, array $success, array $refusals, ?string $notFound = null): CoreResponse
    {
        if (in_array($response->status, $success, true)) {
            return $response;
        }
        if ($response->status === 404 && $notFound !== null) {
            throw new ServiceRefusal('tg', 404, $notFound);
        }
        if ($response->status === 404 || $response->status === 403) {
            throw CoreFailure::notFound();
        }
        $code = $response->errorCode();
        if ($response->status === 429 && in_array('rate_limited', $refusals, true)) {
            throw new ServiceRefusal('tg', 429, 'rate_limited', [], $response->retryAfter());
        }
        if ($code !== null && in_array($response->status, self::REFUSABLE, true) && in_array($code, $refusals, true)) {
            throw new ServiceRefusal('tg', $response->status, $code, $response->fieldErrors(), $response->retryAfter());
        }
        Log::warning('tg answered outside its contract', ['kind' => 'contract', 'service_status' => $response->status, 'code' => $code ?? '-']);

        throw TgUnavailable::status($response->status);
    }

    private static function uuid(string $id): string
    {
        if (preg_match(Reader::UUID, $id) !== 1) {
            throw CoreFailure::notFound();
        }

        return $id;
    }
}
