<?php

declare(strict_types=1);

namespace Tests\Feature\Round8;

use App\Auth\Middleware\EnsureSessionIsValid;
use App\Core\CoreUnavailable;
use App\Core\Data\Notification;
use App\Core\Data\NotificationPaste;
use App\Core\MessagesApi;
use Illuminate\Support\Facades\Http;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\Support\ReadsViews;
use Tests\TestCase;

final class MessagesAndInboxTest extends TestCase
{
    use FakesCore;
    use ReadsViews;

    private const ROOT = 'AbCdEfGhIjKlMnOpQrStUvWxYzAbCdEfGhIjKlMnOpQ';

    private function signedIn(): void
    {
        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $this->actingAs(self::user());
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    private static function notification(array $overrides = []): array
    {
        return $overrides + ['id' => '0199a2b4-0000-7000-8000-0000000000a1', 'type' => 'friend_request', 'created_at' => '2026-11-08T10:00:00Z',
            'updated_at' => '2026-11-08T10:00:00Z', 'read' => false, 'count' => 1,
            'actor' => ['user_id' => '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4b6c', 'username' => 'bob_02', 'rank' => null], 'paste' => null];
    }

    public function test_who_may_message_me_gains_only_my_friends(): void
    {
        $this->signedIn();
        $this->assertSame(['everyone', 'following', 'friends', 'nobody'], MessagesApi::WHO);
        $this->core('GET /dm/identity', Http::response(['identity' => null]));
        $this->core('GET /dm/settings', Http::response(['who' => 'friends']));
        $this->get('/account/messages')->assertOk()->assertViewHas('settings', ['who' => 'friends', 'choices' => MessagesApi::WHO]);
        $this->core('PUT /dm/settings', Http::response(['who' => 'friends']));
        $this->post('/account/messages', ['who' => 'friends'])->assertRedirect('/account/messages')->assertSessionHas('notice.type', 'ok');
        $this->assertSame(['who' => 'friends'], $this->coreBody($this->coreRequests('PUT /dm/settings')[0]));
        $this->post('/account/messages', ['who' => 'strangers'])->assertSessionHasErrors('who');
        $this->assertCount(1, $this->coreRequests('PUT /dm/settings'));
        $this->core('GET /dm/settings', Http::response(['who' => 'all']));
        $this->get('/account/messages')->assertStatus(503);
    }

    public function test_round_8_notifications_carry_a_sealed_actor_and_nothing_about_a_group(): void
    {
        foreach (['friend_request', 'friend_accepted', 'group_invite', 'group_added', 'message_waiting'] as $type) {
            $this->assertSame($type, Notification::fromArray(self::notification(['type' => $type]))->type);
            $this->assertMalformed(self::notification(['type' => $type, 'actor' => null]));
            $this->assertMalformed(self::notification(['type' => $type, 'paste' => ['id' => 'AbCdEf123456', 'title' => null, 'protected' => true]]));
        }
        foreach (['group_removed', 'group_role'] as $type) {
            $this->assertNull(Notification::fromArray(self::notification(['type' => $type, 'actor' => null]))->actor);
            $this->assertMalformed(self::notification(['type' => $type]));
            $this->assertMalformed(self::notification(['type' => $type, 'actor' => null, 'crew' => ['tag' => 'ink']]));
        }
        $this->assertMalformed(self::notification(['type' => 'group_party']));
    }

    public function test_inbox_items_read_back_titles_only_for_protected_pastes_with_their_root(): void
    {
        $paste = NotificationPaste::fromArray(['id' => 'AbCdEf123456', 'title' => null, 'protected' => true, 'vault_entry' => null, 'e2e_root' => self::ROOT]);
        $this->assertSame(['paste' => 'AbCdEf123456', 'root' => self::ROOT, 'entry' => null, 'version' => 0], $paste->vault());
        $this->assertNull(NotificationPaste::fromArray(['id' => 'AbCdEf123456', 'title' => 'hi', 'protected' => false])->vault());
        foreach ([
            ['id' => 'AbCdEf123456', 'title' => null, 'protected' => false, 'e2e_root' => self::ROOT],
            ['id' => 'AbCdEf123456', 'title' => null, 'protected' => true, 'vault_entry' => str_repeat('V', 842)],
            ['id' => 'AbCdEf123456', 'title' => null, 'protected' => true, 'e2e_root' => 'short'],
            ['id' => 'AbCdEf123456', 'title' => null, 'protected' => true, 'e2e_root' => self::ROOT, 'vault_entry' => null, 'vault_version' => 2],
        ] as $broken) {
            try {
                NotificationPaste::fromArray($broken);
                $this->fail('a malformed read-back was accepted');
            } catch (CoreUnavailable) {
                $this->addToAssertionCount(1);
            }
        }

        $this->signedIn();
        $this->core('GET /notifications', Http::response(['items' => [self::notification(['type' => 'comment', 'actor' => null, 'paste' => ['id' => 'AbCdEf123456', 'title' => null, 'protected' => true, 'vault_entry' => null, 'e2e_root' => self::ROOT], 'read' => true])], 'next' => null]));
        $this->core('GET /me/counts', Http::response(['notifications' => 0, 'messages' => 0, 'groups' => 4, 'friend_requests' => 0, 'crew_requests' => 0]));
        $inbox = $this->get('/inbox');
        $inbox->assertOk()->assertViewHas('groupsUnread', 4);
        $this->assertStringContainsString(self::ROOT, $this->viewText($inbox, 'vaults'));
    }

    /** @param array<string, mixed> $data */
    private function assertMalformed(array $data): void
    {
        try {
            Notification::fromArray($data);
            $this->fail('a malformed notification was accepted');
        } catch (CoreUnavailable) {
            $this->addToAssertionCount(1);
        }
    }
}
