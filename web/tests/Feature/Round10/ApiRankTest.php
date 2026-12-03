<?php

declare(strict_types=1);

namespace Tests\Feature\Round10;

use App\Api\Respond;
use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Support\Facades\Http;
use Tests\Feature\Account\Concerns\UsesAccounts;
use Tests\Support\PayFixtures;
use Tests\TestCase;

final class ApiRankTest extends TestCase
{
    use RefreshDatabase;
    use UsesAccounts;

    public function test_the_rank_summary_and_an_order_poll_carry_private_validators(): void
    {
        $this->get('/api/v1/me/rank')->assertStatus(401)->assertJsonPath('error.code', 'unauthorized');
        $this->get('/api/v1/ranks/orders/'.PayFixtures::REF)->assertStatus(401);
        $this->signIn($this->makeUser());
        $this->pay('GET /account', Http::response(PayFixtures::account(['rank' => 'rich', 'credit_cents' => 250])));
        $rank = $this->get('/api/v1/me/rank')->assertOk()->assertJsonPath('rank.rank', 'rich')->assertJsonPath('rank.credit_cents', 250)
            ->assertHeader('Cache-Control', Respond::PRIVATE_REVALIDATE);
        $tag = (string) $rank->headers->get('ETag');
        $this->get('/api/v1/me/rank', ['If-None-Match' => $tag])->assertStatus(304);

        $this->pay('GET /orders/'.PayFixtures::REF, Http::response(['order' => PayFixtures::order()]));
        $order = $this->get('/api/v1/ranks/orders/'.PayFixtures::REF)->assertOk()->assertJsonPath('order.ref', PayFixtures::REF)
            ->assertHeader('Cache-Control', Respond::PRIVATE_REVALIDATE);
        $this->assertIsBool($order->json('order.final'));
        $this->get('/api/v1/ranks/orders/'.PayFixtures::REF, ['If-None-Match' => (string) $order->headers->get('ETag')])->assertStatus(304);
        $this->get('/api/v1/ranks/orders/NOT-A-REF')->assertNotFound()->assertJsonPath('error.code', 'not_found');
        $this->pay('GET /orders/'.PayFixtures::REF, Http::response(['error' => ['code' => 'not_found', 'message' => 'x']], 404));
        $this->get('/api/v1/ranks/orders/'.PayFixtures::REF)->assertNotFound()->assertJsonPath('error.code', 'not_found');
    }
}
