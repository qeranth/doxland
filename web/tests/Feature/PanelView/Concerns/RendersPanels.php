<?php

declare(strict_types=1);

namespace Tests\Feature\PanelView\Concerns;

use App\Core\Data\Contest;
use App\Core\Data\Notification;
use App\Core\Data\PasteMeta;
use App\View\Text;
use Illuminate\Support\ViewErrorBag;

trait RendersPanels
{
    protected const HOSTILE = '<img src=x onerror=alert(1)>"&\'';

    protected const USER_ID = '0199a2c1-1c3d-7e5f-8a9b-0c1d2e3f4a50';

    protected const NOTE_ID = '0199a2c1-1c3d-7e5f-8a9b-0c1d2e3f4a51';

    protected const COMMENT_ID = '0199a2c1-1c3d-7e5f-8a9b-0c1d2e3f4a52';

    /**
     * @param  view-string  $view
     * @param  array<string, mixed>  $data
     */
    protected function render(string $view, array $data): string
    {
        return view($view, $data + ['errors' => new ViewErrorBag])->render();
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    protected static function pasteJson(array $overrides = []): array
    {
        return array_replace([
            'id' => 'Ab3dE5gH9jK1', 'title' => 'grocery list', 'owner_id' => self::USER_ID, 'owner_name' => 'alice_01', 'owner_rank' => null, 'syntax' => 'text',
            'visibility' => 'public', 'status' => 'active', 'tombstone_reason' => null, 'encrypted' => false, 'burn_after_read' => false,
            'has_password' => false, 'comments_enabled' => true, 'size_bytes' => 40, 'line_count' => 4, 'views' => 3, 'comment_count' => 0,
            'pinned' => false, 'created_at' => '2026-11-03T09:00:00Z', 'expires_at' => null, 'status_changed_at' => null,
        ], $overrides);
    }

    /** @param  array<string, mixed>  $overrides */
    protected static function paste(array $overrides = []): PasteMeta
    {
        return PasteMeta::fromArray(self::pasteJson($overrides));
    }

    /** @param  array<string, mixed>  $overrides */
    protected static function notification(array $overrides = []): Notification
    {
        return Notification::fromArray(array_replace([
            'id' => self::NOTE_ID, 'type' => 'comment', 'created_at' => '2026-11-03T09:00:00Z', 'updated_at' => '2026-11-03T09:00:00Z',
            'read' => false, 'count' => 1, 'actor' => ['user_id' => self::USER_ID, 'username' => 'mert_codes', 'rank' => 'rich'],
            'paste' => ['id' => 'Ab3dE5gH9jK1', 'title' => 'grocery list', 'protected' => false], 'comment_id' => self::COMMENT_ID,
            'codes' => null, 'threshold' => null, 'badge' => null, 'contest' => null, 'event' => null,
        ], $overrides));
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @param  list<array<string, mixed>>  $entries
     */
    protected static function contest(string $state, array $entries = [], array $overrides = []): Contest
    {
        return Contest::fromArray(array_replace([
            'week' => '2026-w45', 'theme' => 'rain', 'state' => $state,
            'opens_at' => '2026-11-02T00:00:00Z', 'entry_closes_at' => '2026-11-07T00:00:00Z',
            'voting_closes_at' => '2026-11-09T00:00:00Z', 'final_at' => '2026-11-09T12:00:00Z',
            'entries' => $entries, 'accepted' => count($entries),
            'mine' => ['entry' => null, 'vote' => null, 'can_enter' => false, 'can_vote' => false, 'reason' => null],
        ], $overrides));
    }

    /**
     * @param  array<string, mixed>  $paste
     * @return array<string, mixed>
     */
    protected static function entry(array $paste, ?int $votes = null, ?int $place = null): array
    {
        return ['paste' => self::pasteJson($paste), 'head' => ['  ,-.', ' ( o )', '  `-\''], 'votes' => $votes, 'place' => $place];
    }

    protected static function primaryButtons(string $html): int
    {
        return preg_match_all('#class="btn primary[^"]*"#', $html) ?: 0;
    }

    /** @param  array<string, string|int>  $replace */
    protected static function line(string $key, array $replace = []): string
    {
        return Text::get($key, $replace);
    }

    protected function assertNoQueryStrings(string $html): void
    {
        preg_match_all('#(?:href|action|formaction)="([^"]*)"#', $html, $links);
        foreach ($links[1] as $link) {
            $this->assertStringNotContainsString('?', $link, $link);
        }
    }

    protected function assertEscaped(string $html): void
    {
        $this->assertStringNotContainsString('<img src=x', $html);
        $this->assertStringContainsString('&lt;img src=x onerror=alert(1)&gt;', $html);
    }
}
