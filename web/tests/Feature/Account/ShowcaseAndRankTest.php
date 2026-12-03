<?php

declare(strict_types=1);

namespace Tests\Feature\Account;

use App\Core\Data\PasteMeta;
use App\Core\Ranks;
use App\Models\User;
use App\Support\FormTokens;
use App\Support\MaskedTokens;
use Carbon\CarbonImmutable;
use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Http\Client\Factory;
use Illuminate\Http\Client\Request;
use Illuminate\Support\Facades\Http;
use Tests\Feature\Account\Concerns\UsesAccounts;
use Tests\Support\PayFixtures;
use Tests\TestCase;

final class ShowcaseAndRankTest extends TestCase
{
    use RefreshDatabase;
    use UsesAccounts;

    private User $user;

    protected function setUp(): void
    {
        parent::setUp();
        $this->user = $this->makeUser('zoe_writes');
        $this->useRank('elite');
        Http::fake([self::CORE.'/users/'.$this->user->id.'/pastes?*' => Http::response(['items' => [self::meta('Pin000000001', $this->user->id)], 'next' => null])]);
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    private static function meta(string $id, string $owner, array $overrides = []): array
    {
        return array_merge([
            'id' => $id, 'title' => 'notes', 'owner_id' => $owner, 'owner_name' => 'zoe_writes', 'owner_rank' => 'elite', 'syntax' => 'text',
            'visibility' => 'public', 'status' => 'active', 'tombstone_reason' => null, 'encrypted' => false, 'burn_after_read' => false,
            'has_password' => false, 'comments_enabled' => true, 'size_bytes' => 5, 'line_count' => 1, 'views' => 0, 'comment_count' => 0,
            'pinned' => false, 'created_at' => '2026-11-03T09:00:00Z', 'expires_at' => null, 'status_changed_at' => null,
        ], $overrides);
    }

    private function bioToken(): string
    {
        return MaskedTokens::mask($this->app->make(FormTokens::class)->issue('bio'));
    }

    public function test_the_showcase_shows_the_bio_state_pins_and_candidates(): void
    {
        $this->signIn($this->user);
        $this->coreService('GET /users/'.$this->user->id.'/profile', Http::response([
            'user_id' => $this->user->id, 'rank' => 'elite', 'bio' => null, 'pins' => [], 'bio_state' => 'pending',
        ]));
        $response = $this->get('/account/showcase')->assertOk()->assertViewHas('rank', 'elite')->assertViewHas('bio', ['text' => '', 'state' => 'pending']);
        $this->assertCount(1, (array) $response->viewData('candidates'));
        $this->assertIsString($response->viewData('bioToken'));
    }

    public function test_the_owner_gets_an_unshown_bio_to_edit_but_the_profile_shows_only_a_shown_one(): void
    {
        $this->signIn($this->user);
        $bio = ['text' => 'pending words', 'paste_id' => 'Bio000000001', 'updated_at' => '2026-11-03T09:00:00Z'];
        foreach (['pending', 'held', 'hidden'] as $state) {
            $this->coreService('GET /users/'.$this->user->id.'/profile', Http::response([
                'user_id' => $this->user->id, 'rank' => 'elite', 'bio' => $bio, 'pins' => [], 'bio_state' => $state,
            ]));
            $this->get('/account/showcase')->assertOk()->assertViewHas('bio', ['text' => 'pending words', 'state' => $state]);
            $this->get('/u/zoe_writes')->assertOk()->assertDontSee('pending words');
        }
        $this->coreService('GET /users/'.$this->user->id.'/profile', Http::response([
            'user_id' => $this->user->id, 'rank' => 'elite', 'bio' => $bio, 'pins' => [], 'bio_state' => 'shown',
        ]));
        $this->get('/u/zoe_writes')->assertOk()->assertSee('pending words');
        $this->coreService('GET /users/'.$this->user->id.'/profile', Http::response([
            'user_id' => $this->user->id, 'rank' => 'rich', 'bio' => $bio, 'pins' => [], 'bio_state' => 'shown',
        ]));
        $this->get('/account/showcase')->assertOk()->assertViewHas('bio', ['text' => 'pending words', 'state' => 'shown']);
        $this->get('/u/zoe_writes')->assertOk()->assertDontSee('pending words');
    }

    public function test_a_public_profile_with_a_bio_below_elite_or_a_bio_without_state_none_fails_closed(): void
    {
        $bio = ['text' => 'words', 'paste_id' => 'Bio000000001', 'updated_at' => '2026-11-03T09:00:00Z'];
        $this->coreService('GET /users/'.$this->user->id.'/profile', Http::response([
            'user_id' => $this->user->id, 'rank' => 'rich', 'bio' => $bio, 'pins' => [],
        ]));
        $this->get('/u/zoe_writes')->assertStatus(503);
        $this->signIn($this->user);
        $this->coreService('GET /users/'.$this->user->id.'/profile', Http::response([
            'user_id' => $this->user->id, 'rank' => 'elite', 'bio' => $bio, 'pins' => [], 'bio_state' => 'none',
        ]));
        $this->get('/account/showcase')->assertStatus(503);
    }

    public function test_only_pinnable_pastes_are_offered_or_accepted(): void
    {
        Http::fake([self::CORE.'/users/'.$this->user->id.'/pastes?*' => Http::response(['items' => [
            self::meta('Pin000000001', $this->user->id),
            self::meta('Unl000000001', $this->user->id, ['visibility' => 'unlisted']),
            self::meta('Pwd000000001', $this->user->id, ['has_password' => true]),
            self::meta('Brn000000001', $this->user->id, ['burn_after_read' => true]),
            self::meta('Cnt000000001', $this->user->id, ['max_views' => 5, 'views_left' => 5]),
        ], 'next' => null])]);
        $this->signIn($this->user);
        $this->coreService('GET /users/'.$this->user->id.'/profile', Http::response([
            'user_id' => $this->user->id, 'rank' => 'elite', 'bio' => null, 'pins' => [], 'bio_state' => 'none',
        ]));
        $offered = $this->get('/account/showcase')->assertOk()->viewData('candidates');
        $this->assertIsArray($offered);
        $ids = [];
        foreach ($offered as $paste) {
            $this->assertInstanceOf(PasteMeta::class, $paste);
            $ids[] = $paste->id;
        }
        $this->assertSame(['Pin000000001'], $ids);
        foreach (['Unl000000001', 'Pwd000000001', 'Brn000000001', 'Cnt000000001'] as $id) {
            $this->post('/account/showcase/pins', ['pin_1' => $id])->assertSessionHasErrors('pin_1');
        }
        $this->assertSame([], $this->recordedPuts());
    }

    public function test_a_profile_from_core_that_shows_pins_of_another_user_fails_closed(): void
    {
        $this->signIn($this->user);
        $this->coreService('GET /users/'.$this->user->id.'/profile', Http::response([
            'user_id' => $this->user->id, 'rank' => 'elite', 'bio' => null, 'pins' => [self::meta('Pin000000009', PayFixtures::UUID_A)],
        ]));
        $this->get('/account/showcase')->assertStatus(503);
    }

    public function test_bio_saves_are_validated_tokened_and_idempotent(): void
    {
        $this->signIn($this->user);
        $this->coreService('PUT /account/bio', Http::sequence()
            ->push(['paste_id' => 'Bio000000001', 'bio_state' => 'pending'])
            ->push(['error' => ['code' => 'no_change', 'message' => 'x']], 409)
            ->push(['error' => ['code' => 'forbidden', 'message' => 'x', 'reason' => 'rank_required']], 403));
        $this->post('/account/showcase/bio', ['content' => 'hi'])->assertSessionHasErrors('form_token');
        $this->post('/account/showcase/bio', ['form_token' => $this->bioToken(), 'content' => "  \r\n "])->assertSessionHasErrors('content');
        $this->post('/account/showcase/bio', ['form_token' => $this->bioToken(), 'content' => str_repeat('é', 501)])->assertSessionHasErrors('content');
        $this->post('/account/showcase/bio', ['form_token' => $this->bioToken(), 'content' => "a\u{202E}b"])->assertSessionHasErrors('content');
        $this->post('/account/showcase/bio', ['form_token' => $this->bioToken(), 'content' => "a\0b"])->assertSessionHasErrors('content');
        $this->assertSame([], $this->recordedPuts());

        $token = $this->bioToken();
        $this->post('/account/showcase/bio', ['form_token' => $token, 'content' => "line one\r\nline two "])->assertRedirect('/account/showcase')->assertSessionHas('notice.type', 'ok');
        $this->post('/account/showcase/bio', ['form_token' => $this->bioToken(), 'content' => 'line one'])->assertSessionHasErrors('content');
        $this->post('/account/showcase/bio', ['form_token' => $this->bioToken(), 'content' => 'other'])->assertSessionHasErrors('content');
        $puts = $this->recordedPuts();
        $this->assertCount(3, $puts);
        $this->assertSame(['content' => "line one\nline two"], self::bodyOf($puts[0]));
    }

    public function test_bio_deletion_needs_confirmation(): void
    {
        $this->signIn($this->user);
        $this->post('/account/showcase/bio/delete')->assertSessionHas('notice.type', 'error');
        $this->coreService('POST /account/bio/delete', Http::response('', 204));
        $this->post('/account/showcase/bio/delete', ['confirm' => '1'])->assertSessionHas('notice.type', 'ok');
    }

    public function test_pins_accept_only_offered_distinct_pastes(): void
    {
        $this->signIn($this->user);
        $this->post('/account/showcase/pins', ['pin_1' => 'Pin000000001', 'pin_2' => 'Pin000000001'])->assertSessionHasErrors('pin_2');
        $this->post('/account/showcase/pins', ['pin_1' => '../etc/passwd'])->assertSessionHasErrors('pin_1');
        $this->post('/account/showcase/pins', ['pin_1' => 'Oth000000001'])->assertSessionHasErrors('pin_1');
        $this->assertSame([], $this->recordedPuts());
        $this->coreService('PUT /account/pins', Http::sequence()
            ->push(['pins' => [self::meta('Pin000000001', $this->user->id)]])
            ->push(['error' => ['code' => 'validation_failed', 'message' => 'x', 'fields' => ['paste_ids' => ['not_pinnable']]]], 422));
        $this->post('/account/showcase/pins', ['pin_3' => 'Pin000000001'])->assertSessionHas('notice.type', 'ok');
        $this->post('/account/showcase/pins', [])->assertSessionHasErrors('pins');
        $puts = $this->recordedPuts();
        $this->assertSame(['paste_ids' => ['Pin000000001']], self::bodyOf($puts[0]));
        $this->assertSame(['paste_ids' => []], self::bodyOf($puts[1]));
    }

    public function test_the_rank_page_lists_grants_orders_and_credit_and_drops_cached_limits(): void
    {
        $this->signIn($this->user);
        $this->withSession([Ranks::SESSION_KEY => ['user' => $this->user->id, 'at' => CarbonImmutable::now()->getTimestamp(), 'data' => []]]);
        $this->pay('GET /account', Http::response(PayFixtures::account()));
        $this->pay('GET /account/orders', Http::response(['items' => [PayFixtures::orderSummary()], 'next' => 'CursorCursorCursor01']));
        $this->pay('GET /account/credit', Http::response(['items' => [PayFixtures::creditEntry()], 'next' => null]));
        $this->get('/account/rank')->assertOk()->assertViewHas('orders')->assertViewHas('credit');
        $cached = session(Ranks::SESSION_KEY);
        $this->assertTrue(! is_array($cached) || ($cached['data'] ?? []) !== []);
        [$orders] = $this->serviceRequests('pay', 'GET /account/orders');
        $this->assertStringEndsWith('?limit=10', $orders->url());
        $this->get('/account/rank/orders')->assertOk()->assertViewHas('next', 'http://127.0.0.1/account/rank/orders/after/CursorCursorCursor01');
        $this->get('/account/rank/orders/after/CursorCursorCursor01')->assertOk();
        $this->assertStringEndsWith('?limit=50&after=CursorCursorCursor01', $this->serviceRequests('pay', 'GET /account/orders')[2]->url());
        $this->get('/account/rank/credit')->assertOk()->assertViewHas('next', null);
        $this->get('/account/rank/credit/after/short')->assertNotFound();
    }

    /**
     * @return list<Request>
     *
     * @phpstan-impure
     */
    private function recordedPuts(): array
    {
        $sent = [];
        foreach ($this->app->make(Factory::class)->recorded() as [$request]) {
            if ($request->method() === 'PUT') {
                $sent[] = $request;
            }
        }

        return $sent;
    }
}
