<?php

declare(strict_types=1);

namespace Tests\Feature\Public;

use App\Auth\Middleware\EnsureSessionIsValid;
use App\Core\Ranks;
use App\Models\User;
use Carbon\CarbonImmutable;
use Illuminate\Support\Facades\Http;
use Illuminate\Testing\TestResponse;
use Symfony\Component\HttpFoundation\Response;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\Support\ReadsViews;
use Tests\TestCase;

final class RankTierFormsTest extends TestCase
{
    use FakesCore;
    use ReadsViews;

    private const ID = 'Ab3dE5gH9jK1';

    private static function user(): User
    {
        $user = new User;
        $user->forceFill(['id' => '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b', 'username' => 'alice_01', 'role' => 'user', 'locale' => 'en']);

        return $user;
    }

    /**
     * @param  array<string, string>  $overrides
     * @return TestResponse<Response>
     */
    private function create(array $overrides = []): TestResponse
    {
        return $this->post('/new', array_merge([
            'form_token' => $this->formToken(),
            'title' => 'hello',
            'content' => "text\n",
            'syntax' => 'auto',
            'display' => 'auto',
            'expiry' => '1d',
            'visibility' => 'public',
            'comments_enabled' => '1',
            'encrypted' => '0',
            'pow_challenge' => '',
            'pow_nonce' => '',
        ], $overrides));
    }

    /**
     * @param  TestResponse<Response>  $response
     * @return array<array-key, mixed>
     */
    private function meta(TestResponse $response): array
    {
        $meta = $response->viewData('fieldsMeta');

        return is_array($meta) ? $meta : [];
    }

    public function test_guests_get_the_guest_tier_on_the_form(): void
    {
        $form = $this->get('/new')->assertOk()->assertSee('data-content-max="524288"', false)->assertSee('data-pow-scope="paste"', false);
        $this->assertSame(['10m', '1h', '1d', '1w', '1M'], $form->viewData('expiries'));
        $this->assertSame('1M', $this->viewArray($form, 'values')['expiry']);
        $this->assertTrue($form->viewData('powRequired'));
    }

    public function test_content_above_the_tier_cap_is_refused_locally_with_the_limit(): void
    {
        $refused = $this->create(['content' => str_repeat('a', 524_289)])->assertStatus(422);
        $this->assertSame(['too_long'], $this->fieldError($refused, 'content'));
        $this->assertSame(['content' => ['limit' => 524_288]], $this->meta($refused));
        $this->assertSame([], $this->coreRequests('POST /pastes'));
    }

    public function test_never_and_other_paid_expiries_need_a_rank(): void
    {
        $refused = $this->create(['expiry' => 'never'])->assertStatus(422);
        $this->assertSame(['rank_required'], $this->fieldError($refused, 'expiry'));
        $this->assertSame(['expiry' => ['allowed' => ['10m', '1h', '1d', '1w', '1M']]], $this->meta($refused));
        $this->assertSame(['unknown_expiry'], $this->fieldError($this->create(['expiry' => '2y'])->assertStatus(422), 'expiry'));
        $this->assertSame([], $this->coreRequests('POST /pastes'));
    }

    public function test_an_absent_expiry_takes_the_tier_default(): void
    {
        $this->core('POST /pastes', Http::response(['paste' => self::paste(), 'delete_token' => null], 201));
        $fields = ['form_token' => $this->formToken(), 'title' => '', 'content' => 'x', 'syntax' => 'auto', 'visibility' => 'public'];
        $this->post('/new', $fields)->assertStatus(303);
        [$request] = $this->coreRequests('POST /pastes');
        $this->assertSame('1M', $this->coreBody($request)['expiry']);
    }

    public function test_core_tier_refusals_reach_the_form_with_their_metadata(): void
    {
        $this->core('POST /pastes', self::coreError(422, 'validation_failed', [
            'fields' => ['content' => ['too_long']],
            'fields_meta' => ['content' => ['limit' => 524_288], 'expiry' => ['allowed' => ['10m', 'forever']]],
        ]));
        $refused = $this->create()->assertStatus(422);
        $this->assertSame(['content' => ['limit' => 524_288]], $this->meta($refused));
    }

    public function test_paid_tiers_keep_their_limits_and_a_refusal_drops_the_cached_tier(): void
    {
        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $this->useRank('elite');
        $user = self::user();
        $form = $this->actingAs($user)->get('/new')->assertOk()->assertSee('data-content-max="2097152"', false);
        $this->assertSame('never', $this->viewArray($form, 'values')['expiry']);
        $this->assertFalse($form->viewData('powRequired'));
        $this->assertTrue(session()->has(Ranks::SESSION_KEY));
        $this->actingAs($user)->get('/new')->assertOk();
        $this->assertCount(1, $this->coreRequests('GET /account/limits'));

        $this->core('POST /pastes', self::coreError(422, 'validation_failed', ['fields' => ['expiry' => ['rank_required']], 'fields_meta' => ['expiry' => ['allowed' => ['10m', '1h', '1d', '1w', '1M', '1y']]]]));
        $refused = $this->actingAs($user)->post('/new', ['form_token' => $this->formToken(), 'title' => '', 'content' => 'x', 'syntax' => 'auto', 'visibility' => 'public', 'expiry' => 'never'])->assertStatus(422);
        $this->assertSame(['rank_required'], $this->fieldError($refused, 'expiry'));
        $this->assertCount(1, $this->coreRequests('POST /pastes'));
        $this->assertCount(2, $this->coreRequests('GET /account/limits'));
    }

    public function test_limits_cached_for_another_user_or_too_long_are_refetched(): void
    {
        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $this->withSession([Ranks::SESSION_KEY => ['user' => '0199a2b4-0000-7000-8000-000000000999', 'at' => CarbonImmutable::now()->getTimestamp(), 'data' => ['rank' => 'elite', 'tier' => self::tiers()[3]]]]);
        $form = $this->actingAs(self::user())->get('/new')->assertOk();
        $this->assertTrue($form->viewData('powRequired'));
        $this->travel(61)->seconds();
        $this->actingAs(self::user())->get('/new')->assertOk();
        $this->assertCount(2, $this->coreRequests('GET /account/limits'));
    }

    public function test_an_edit_keeps_room_for_a_paste_made_under_a_higher_rank(): void
    {
        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $user = self::user();
        $paste = self::paste(['size_bytes' => 1_500_000]);
        $this->core('GET /pastes/'.self::ID.'/meta', Http::response(['paste' => $paste, 'viewer' => self::viewer(['is_owner' => true, 'can_edit' => true])]));
        $this->core('GET /pastes/'.self::ID.'/content', Http::response(['paste' => $paste, 'content' => 'x', 'etag' => null]));
        $form = $this->actingAs($user)->get('/p/'.self::ID.'/edit')->assertOk()->assertSee('data-content-max="1500000"', false);
        $this->assertSame(['10m', '1h', '1d', '1w', '1M', '1y'], $form->viewData('expiries'));

        $base = ['form_token' => $this->formToken('edit'), 'base_revision' => '1', 'title' => 't', 'syntax' => 'auto', 'visibility' => 'public', 'message' => ''];
        $tooLong = $this->actingAs($user)->post('/p/'.self::ID.'/edit', $base + ['content' => str_repeat('a', 1_500_001), 'expiry' => 'keep'])->assertStatus(422);
        $this->assertSame(['content' => ['limit' => 1_500_000]], $this->meta($tooLong));
        $never = $this->actingAs($user)->post('/p/'.self::ID.'/edit', ['form_token' => $this->formToken('edit')] + $base + ['content' => 'b', 'expiry' => 'never'])->assertStatus(422);
        $this->assertSame(['rank_required'], $this->fieldError($never, 'expiry'));
        $this->assertSame([], $this->coreRequests('POST /pastes/'.self::ID.'/revisions'));
    }
}
