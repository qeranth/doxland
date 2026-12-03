<?php

declare(strict_types=1);

namespace Tests\Feature\View;

use App\Core\Data\RankTier;
use App\Pay\Data\PayCatalog;
use App\Pay\Data\PayOrder;
use App\Support\Internal\Reader;
use App\Support\Qr\QrRender;
use App\View\Components\RankBadge;
use App\View\Money;
use Illuminate\Support\Facades\Blade;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\ViewErrorBag;
use PHPUnit\Framework\Attributes\DataProvider;
use Tests\TestCase;

final class RanksPagesTest extends TestCase
{
    private const REF = '7kq2m9xd4hpazr1c';

    private const TRON = 'TQrY8tryqsYVCYS3MFbtffiPp2ccyn4STm';

    private const TON = 'UQAbCdEfGhIjKlMnOpQrStUvWxYz0123456789_-AbCdEfGh';

    private const TXID = '9f3c0d1e2f3a4b5c6d7e8f9a0b1c2d3e4f5a6b7c8d9e0f1a2b3c4d5e6f7a8b9c';

    protected function setUp(): void
    {
        parent::setUp();
        $this->withoutVite();
        Http::fake(['*' => Http::response(['error' => ['code' => 'unavailable']], 503)]);
        $this->app->setLocale('en');
        $this->app['request']->setLaravelSession($this->app['session.store']);
    }

    public function test_the_badge_renders_only_known_ranks_with_one_space_and_no_colour_on_the_name(): void
    {
        $this->assertSame(' <span class="rank rank-rich" title="rich: a paid rank with cosmetic perks and higher limits">[rich]</span>', RankBadge::html('rich')->toHtml());
        $this->assertSame('name <span class="rank rank-elite" title="elite: a paid rank with cosmetic perks and higher limits">[elite]</span>.', Blade::render('name<x-rank-badge :rank="$r" />.', ['r' => 'elite']));
        foreach ([null, 'none', 'RICH', 'rich ', '<b>', 'admin', 1, ['rich']] as $bad) {
            $this->assertSame('name.', Blade::render('name<x-rank-badge :rank="$r" />.', ['r' => $bad]));
            $this->assertSame('', RankBadge::html($bad)->toHtml());
        }
        $this->app->setLocale('ar');
        $this->assertStringEndsWith('>[elite]</span>', RankBadge::html('elite')->toHtml());
        $this->assertSame('rich', RankBadge::known('rich'));
    }

    /** @return iterable<string, array{string, int, string}> */
    public static function amounts(): iterable
    {
        yield 'en' => ['en', 2500, '$25.00'];
        yield 'en large' => ['en', 900_719_925_474_099_312, '$9,007,199,254,740,993.12'];
        yield 'en negative' => ['en', -2140, '-$21.40'];
        yield 'en negative cents' => ['en', -5, '-$0.05'];
        yield 'tr' => ['tr', 123_456, '$1.234,56'];
        yield 'de' => ['de', 2500, "25,00\u{00A0}$"];
        yield 'fa' => ['fa', 1999, "\u{200E}$\u{06F1}\u{06F9}\u{066B}\u{06F9}\u{06F9}"];
        yield 'bn' => ['bn', 2007, "২০.০৭\u{00A0}US$"];
        yield 'ar keeps the symbol whole on right-to-left pages' => ['ar', 2500, "\u{200F}25.00\u{00A0}US$\u{200E}"];
    }

    #[DataProvider('amounts')]
    public function test_dollar_amounts_are_exact_integers_in_the_locale_currency_pattern(string $locale, int $cents, string $expected): void
    {
        $this->app->setLocale($locale);
        $this->assertSame($expected, Money::usd($cents));
    }

    public function test_money_helpers_never_round_and_refuse_malformed_values(): void
    {
        $this->assertSame('+$3.00', Money::signedUsd(300));
        $this->assertSame('-$3.00', Money::signedUsd(-300));
        $this->assertSame('1 star', Money::stars(1));
        $this->assertSame('2,500 stars', Money::stars(2500));
        $this->assertSame('7kq2-m9xd-4hpa-zr1c', Money::ref(self::REF));
        $this->assertSame('not-a-ref', Money::ref('not-a-ref'));
        $this->assertSame('22.000213', Money::amountText('22.000213'));
        foreach (['1e3', '22.10', '-1', '0x10', ' 1', '1.'] as $bad) {
            $this->assertSame('-', Money::amountText($bad));
        }
        $this->assertSame('100012.34', Money::e8(10_001_234_000_000));
        $this->assertSame('1.0001', Money::e8(100_010_000));
        $this->assertSame('0.00', Money::e8(0));
        $this->assertSame('2.00 %', Money::bps(200));
        $this->app->setLocale('tr');
        $this->assertSame('1.000 yıldız', Money::stars(1000));
    }

    public function test_the_ranks_page_shows_every_tier_and_the_prices_and_asks_guests_to_register(): void
    {
        $html = $this->render('ranks.index', [
            'tiers' => self::tiers(),
            'catalog' => self::catalog(['account' => null, 'products' => self::products(false)]),
            'rank' => null,
            'signedIn' => false,
            'channelUrl' => 'https://t.me/doxlandnet',
        ]);
        $this->assertMatchesRegularExpression('#<th scope="col"><span class="sr-only">perk</span></th>\s*<th scope="col">guest</th>\s*<th scope="col">user</th>\s*<th scope="col"> <span class="rank rank-rich"[^>]*>\[rich\]</span></th>\s*<th scope="col"> <span class="rank rank-elite"[^>]*>\[elite\]</span></th>#', $html);
        $this->assertMatchesRegularExpression('#<th scope="row">biggest paste</th>\s*<td class="nowrap"><bdi>512 KB</bdi></td>\s*<td class="nowrap"><bdi>1 MB</bdi></td>\s*<td class="nowrap"><bdi>1.5 MB</bdi></td>\s*<td class="nowrap"><bdi>2 MB</bdi></td>#', $html);
        $this->assertMatchesRegularExpression('#<th scope="row">keep pastes up to</th>\s*<td class="nowrap"><bdi>1 month</bdi></td>\s*<td class="nowrap"><bdi>1 year</bdi></td>\s*<td class="nowrap"><bdi>never</bdi></td>#', $html);
        $this->assertMatchesRegularExpression('#<th scope="row">new pastes per hour</th>\s*<td class="nowrap"><bdi>20</bdi></td>\s*<td class="nowrap"><bdi>60</bdi></td>\s*<td class="nowrap"><bdi>150</bdi></td>\s*<td class="nowrap"><bdi>300</bdi></td>#', $html);
        $this->assertMatchesRegularExpression('#<th scope="row">browser check when posting</th>\s*<td class="nowrap"><bdi>yes</bdi></td>\s*<td class="nowrap"><bdi>yes</bdi></td>\s*<td class="nowrap"><bdi>no</bdi></td>\s*<td class="nowrap"><bdi>no</bdi></td>#', $html);
        $this->assertMatchesRegularExpression('#<th scope="row">collections / pastes in each</th>\s*<td class="nowrap"><bdi>-</bdi></td>\s*<td class="nowrap"><bdi><bdi class="nowrap" dir="ltr">20 / 100</bdi></bdi></td>\s*<td class="nowrap"><bdi><bdi class="nowrap" dir="ltr">50 / 250</bdi></bdi></td>\s*<td class="nowrap"><bdi><bdi class="nowrap" dir="ltr">100 / 500</bdi></bdi></td>#', $html);
        $this->assertMatchesRegularExpression('#<th scope="row">profile text and pinned pastes</th>\s*<td class="nowrap"><bdi>-</bdi></td>\s*<td class="nowrap"><bdi>-</bdi></td>\s*<td class="nowrap"><bdi>-</bdi></td>\s*<td class="nowrap"><bdi>text and 5 pins</bdi></td>#', $html);
        $this->assertStringContainsString('<bdi>$10.00</bdi>', $html);
        $this->assertStringContainsString('<bdi>2,500 stars</bdi>', $html);
        $this->assertStringNotContainsString('/ranks/buy/', $html);
        $this->assertStringContainsString('<a class="act" href="http://127.0.0.1/register">[&nbsp;create an account&nbsp;]</a>', $html);
        $this->assertStringContainsString('<a href="https://t.me/doxlandnet" rel="noopener noreferrer" dir="ltr">[&nbsp;@doxlandnet&nbsp;]</a>', $html);
        $this->assertSame(4, mb_substr_count($html, '<section class="tier-card"'));
        $this->assertStringContainsString('they never buy reach or skip moderation.', $html);
        $this->assertNoQueryStrings($html, ['https://t.me/']);
    }

    public function test_the_ranks_page_offers_only_what_the_account_may_buy(): void
    {
        $rich = $this->render('ranks.index', [
            'tiers' => self::tiers(),
            'catalog' => self::catalog(['account' => self::account('rich'), 'products' => self::products(true, 'rich')]),
            'rank' => 'rich',
            'signedIn' => true,
            'channelUrl' => 'https://t.me/doxlandnet',
        ]);
        $this->assertStringNotContainsString('/ranks/buy/rich', $rich);
        $this->assertStringNotContainsString('/ranks/buy/elite', $rich);
        $this->assertStringContainsString('<a class="btn" href="http://127.0.0.1/ranks/buy/upgrade">[&nbsp;upgrade to elite: $15.00&nbsp;]</a>', $rich);
        $this->assertStringContainsString('your rank: <span class="rank rank-rich"', $rich);
        $user = $this->render('ranks.index', [
            'tiers' => self::tiers(),
            'catalog' => self::catalog(),
            'rank' => null,
            'signedIn' => true,
            'channelUrl' => 'https://t.me/doxlandnet',
        ]);
        $this->assertStringContainsString('<a href="http://127.0.0.1/ranks/buy/elite" aria-label="buy elite">[&nbsp;buy&nbsp;]</a>', $user);
        $this->assertStringContainsString('<a class="btn" href="http://127.0.0.1/ranks/buy/rich">[&nbsp;buy rich&nbsp;]</a>', $user);
        $this->assertStringContainsString('your rank: none yet, a free account.', $user);
        $frozen = $this->render('ranks.index', [
            'tiers' => self::tiers(),
            'catalog' => self::catalog(['account' => self::account('none', true)]),
            'rank' => null,
            'signedIn' => true,
            'channelUrl' => 'not a channel',
        ]);
        $this->assertStringContainsString('buying is paused for this account.', $frozen);
        $this->assertStringNotContainsString('/ranks/buy/', $frozen);
        $this->assertStringNotContainsString('announced on telegram', $frozen);
    }

    public function test_checkout_lists_the_offered_networks_and_disables_what_cannot_pay(): void
    {
        $html = $this->render('ranks.buy', [
            'product' => 'elite',
            'catalog' => self::catalog(),
            'creditCents' => 300,
            'formToken' => str_repeat('A', 43),
            'networks' => [['code' => 'tron', 'name' => 'TRON', 'assets' => ['TRX', 'USDT']], ['code' => 'bitcoin', 'name' => 'Bitcoin', 'assets' => ['BTC']]],
        ]);
        $this->assertStringContainsString('<form method="post" action="http://127.0.0.1/ranks/buy/elite" class="form narrow" data-nav="reload">', $html);
        $this->assertStringContainsString('<input type="hidden" name="form_token" value="'.str_repeat('A', 43).'">', $html);
        $this->assertStringContainsString('<option value="tron" >TRON (TRX, USDT)</option>', $html);
        $this->assertStringContainsString('<option value="bitcoin" >Bitcoin (BTC)</option>', $html);
        $this->assertStringNotContainsString('value="ethereum"', $html);
        $this->assertMatchesRegularExpression('#<option value="USDT"\s+selected\s*>USDT</option>\s*<option value="BTC"\s*>BTC</option>\s*<option value="TRX"\s*>TRX</option>#', $html);
        $bitcoinFirst = $this->render('ranks.buy', [
            'product' => 'elite', 'catalog' => self::catalog(), 'creditCents' => 0, 'formToken' => str_repeat('A', 43),
            'networks' => [['code' => 'bitcoin', 'name' => 'Bitcoin', 'assets' => ['BTC']], ['code' => 'tron', 'name' => 'TRON', 'assets' => ['TRX', 'USDT']]],
        ]);
        $this->assertMatchesRegularExpression('#<option value="BTC"\s+selected\s*>BTC</option>#', $bitcoinFirst);
        $this->assertStringContainsString('use my balance ($3.00): you pay $22.00', $html);
        $this->assertMatchesRegularExpression('#name="method" value="crypto"\s+checked\s*><span class="m-name">crypto#', $html);
        $this->assertMatchesRegularExpression('#name="method" value="credit"\s+disabled\s*><span class="m-name">your doxland balance#', $html);
        $this->assertStringContainsString('needs $25.00, you have $3.00.', $html);
        $this->assertStringContainsString('2,500 stars, paid in telegram from any telegram account.', $html);
        $this->assertMatchesRegularExpression('#<td class="nowrap" data-label="smallest payment"><bdi>\$5.00</bdi></td>#', $html);
        $this->assertStringContainsString('USDT (TRC-20)', $html);
        $this->assertNoQueryStrings($html);
    }

    public function test_checkout_prefers_credit_that_covers_the_price_and_keeps_the_network_minimum(): void
    {
        $html = $this->render('ranks.buy', [
            'product' => 'elite',
            'catalog' => self::catalog(),
            'creditCents' => 4000,
            'formToken' => str_repeat('A', 43),
            'networks' => [['code' => 'tron', 'name' => 'TRON', 'assets' => ['TRX', 'USDT']], ['code' => 'bitcoin', 'name' => 'Bitcoin', 'assets' => ['BTC']]],
        ]);
        $this->assertMatchesRegularExpression('#name="method" value="credit"\s+checked\s*><span class="m-name">your doxland balance#', $html);
        $this->assertMatchesRegularExpression('#name="method" value="crypto"\s*><span class="m-name">crypto#', $html);
        $this->assertStringContainsString('use my balance ($24.00): you pay $1.00</label>', $html);
        $this->assertStringNotContainsString('asks for $0.00', $html);
    }

    public function test_checkout_explains_refusals_without_a_form(): void
    {
        $html = $this->render('ranks.buy', [
            'product' => 'upgrade',
            'catalog' => self::catalog(),
            'creditCents' => 0,
            'formToken' => str_repeat('A', 43),
            'networks' => [],
        ]);
        $this->assertStringContainsString('upgrade to elite', $html);
        $this->assertStringContainsString('your current rank cannot buy this. rich accounts upgrade to elite instead.', $html);
        $this->assertStringNotContainsString('<form method="post" action="http://127.0.0.1/ranks/buy', $html);
    }

    public function test_a_crypto_order_shows_the_exact_amount_address_and_client_hooks(): void
    {
        $order = self::order();
        $html = $this->render('ranks.order', [
            'order' => $order,
            'invoice' => $order->latestInvoice(),
            'qr' => QrRender::payment(self::TRON),
            'statusUrl' => '/ranks/orders/'.self::REF.'/status',
            'remainderNetworks' => [],
            'claims' => 3,
        ]);
        $this->assertStringContainsString('<div class="order" data-order data-status-url="/ranks/orders/'.self::REF.'/status" data-state="open" data-seconds-left="1781">', $html);
        $this->assertStringContainsString('<code dir="ltr">7kq2-m9xd-4hpa-zr1c</code>', $html);
        $this->assertStringContainsString('<p class="order-state"><span data-order-status role="status">payment seen, being confirmed</span> <span data-order-countdown>30 minutes left</span> <a href="http://127.0.0.1/ranks/orders/'.self::REF.'" class="nowrap">[&nbsp;check again&nbsp;]</a></p>', $html);
        $this->assertStringContainsString('<code dir="ltr" id="pay-amount">22.000213</code> <span dir="ltr">USDT</span></span> <button type="button" class="linkish" data-copy="#pay-amount" hidden><span class="w-set"><span data-label="copy">[&nbsp;copy&nbsp;]</span><span data-label="copied" aria-hidden="true">[&nbsp;copied&nbsp;]</span></span></button>', $html);
        $this->assertStringContainsString('<td><bdi dir="ltr">TRON (TRC-20)</bdi></td>', $html);
        $this->assertStringContainsString('<code dir="ltr" id="pay-address" class="pay-address">'.self::TRON.'</code>', $html);
        $this->assertStringNotContainsString('data-wallet-link', $html);
        $this->assertStringContainsString('<pre class="qr" dir="ltr" aria-hidden="true">', $html);
        $this->assertStringContainsString('scan with a wallet app: the address', $html);
        $this->assertStringContainsString('<p class="order-state" data-order-confirmations >1 payment seen · confirming <bdi class="nowrap" dir="ltr">7 / 19</bdi></p>', $html);
        $this->assertStringContainsString('data-label="confirmations"><span class="v"><bdi class="nowrap" dir="ltr">7 / 19</bdi></span>', $html);
        $this->assertStringContainsString('<section data-order-transfers  aria-labelledby="transfers-title">', $html);
        $this->assertStringNotContainsString('pay before Nov 3', $html);
        $this->assertStringContainsString('<summary>[&nbsp;i paid: tell us the transaction id&nbsp;]</summary>', $html);
        $this->assertStringContainsString('<input type="hidden" name="network" value="tron">', $html);
        $this->assertStringContainsString('pattern="[0-9a-fA-F]{64}"', $html);
        $this->assertStringContainsString('3 tries left', $html);
        $this->assertStringNotContainsString('cancel order', $html);
        $this->assertStringNotContainsString('id="pay-comment"', $html);
        $this->assertNoQueryStrings($html);
    }

    public function test_payment_values_stay_ascii_and_left_to_right_on_right_to_left_pages(): void
    {
        $order = self::order();
        $this->app->setLocale('fa');
        $html = $this->render('ranks.order', [
            'order' => $order,
            'invoice' => $order->latestInvoice(),
            'qr' => null,
            'statusUrl' => '/ranks/orders/'.self::REF.'/status',
            'remainderNetworks' => [],
            'claims' => 0,
        ]);
        $this->assertStringContainsString('<html lang="fa" dir="rtl" data-theme="classic" ', $html);
        $this->assertStringContainsString('<code dir="ltr" id="pay-amount">22.000213</code>', $html);
        $this->assertStringContainsString('<code dir="ltr" class="wrap-any">'.self::TXID.'</code>', $html);
        $this->assertStringContainsString('<code dir="ltr">7kq2-m9xd-4hpa-zr1c</code>', $html);
        $this->assertStringNotContainsString('<summary>', $html);
        $this->assertStringContainsString('۲۵٫۰۰', $html);
    }

    public function test_an_open_order_with_a_partial_payment_says_what_is_still_due(): void
    {
        $order = self::order(['credit_applied_cents' => 0, 'funded' => 1500, 'due' => 1000]);
        $html = $this->render('ranks.order', [
            'order' => $order,
            'invoice' => $order->latestInvoice(),
            'qr' => null,
            'statusUrl' => '/ranks/orders/'.self::REF.'/status',
            'remainderNetworks' => [],
            'claims' => 3,
        ]);
        $this->assertMatchesRegularExpression('#<bdi>\$25\.00</bdi>\s+· <bdi>due \$10\.00</bdi>#', $html);
        $untouched = self::order(['credit_applied_cents' => 0, 'funded' => 0, 'due' => 2500]);
        $this->assertStringNotContainsString('due $', $this->render('ranks.order', ['order' => $untouched, 'invoice' => $untouched->latestInvoice(), 'qr' => null,
            'statusUrl' => '/ranks/orders/'.self::REF.'/status', 'remainderNetworks' => [], 'claims' => 3]));
    }

    public function test_a_ton_order_requires_the_comment_and_links_the_wallet(): void
    {
        $uri = 'ton://transfer/'.self::TON.'?amount=4250000001&text=dx7kq2m9xd4hpazr1c';
        $order = self::order(['invoices' => [self::invoice([
            'network' => 'ton', 'asset' => 'TON', 'decimals' => 9, 'address' => self::TON, 'amount' => '4250000001', 'amount_text' => '4.250000001',
            'ton_comment' => 'dx7kq2m9xd4hpazr1c', 'payment_uri' => $uri, 'state' => 'open', 'transfers' => [],
        ])], 'actions' => ['cancel' => true, 'remainder' => false, 'claim' => false, 'stars_link' => false]]);
        $html = $this->render('ranks.order', [
            'order' => $order,
            'invoice' => $order->latestInvoice(),
            'qr' => QrRender::payment($uri),
            'statusUrl' => '/ranks/orders/'.self::REF.'/status',
            'remainderNetworks' => [],
            'claims' => 3,
        ]);
        $this->assertStringContainsString('<code dir="ltr" id="pay-comment">dx7kq2m9xd4hpazr1c</code> <strong class="tag-danger">(required)</strong>', $html);
        $this->assertStringContainsString('<a href="ton://transfer/'.self::TON.'?amount=4250000001&amp;text=dx7kq2m9xd4hpazr1c" data-wallet-link>[&nbsp;open in wallet&nbsp;]</a>', $html);
        $this->assertStringContainsString('scan with a wallet app: the payment link', $html);
        $this->assertMatchesRegularExpression('#<p class="order-state" data-order-confirmations\s+hidden\s*>0 payments seen</p>#', $html);
        $this->assertMatchesRegularExpression('#<section data-order-transfers\s+hidden\s+aria-labelledby="transfers-title">#', $html);
        $this->assertStringContainsString('<form method="post" action="http://127.0.0.1/ranks/orders/'.self::REF.'/cancel" class="form narrow">', $html);
        $this->assertStringContainsString('<input type="checkbox" name="confirm" value="1" required>yes, cancel it', $html);
        $this->assertStringContainsString('<span data-order-status role="status">waiting for your payment</span>', $html);
    }

    public function test_a_stars_order_offers_the_telegram_link_and_retries_a_failed_one(): void
    {
        $link = 'https://t.me/$AbCdEfGhIjKl';
        $stars = self::order(['method' => 'stars', 'currency' => 'XTR', 'price' => 2500, 'credit_applied_cents' => 0, 'due' => 2500, 'invoices' => [],
            'stars' => ['stars' => 2500, 'link' => $link, 'link_state' => 'ready'], 'seconds_left' => 3550]);
        $html = $this->render('ranks.order', [
            'order' => $stars,
            'invoice' => null,
            'qr' => QrRender::encode($link),
            'statusUrl' => '/ranks/orders/'.self::REF.'/status',
            'remainderNetworks' => [],
            'claims' => 0,
        ]);
        $this->assertStringContainsString('<a class="btn primary" href="https://t.me/$AbCdEfGhIjKl" data-stars-link rel="noopener noreferrer">[&nbsp;pay in telegram&nbsp;]</a>', $html);
        $this->assertStringContainsString('<code class="share-url" id="stars-link" dir="ltr">https://t.me/$AbCdEfGhIjKl</code>', $html);
        $this->assertStringContainsString('any telegram account can pay this link; the rank goes to this doxland account.', $html);
        $this->assertStringContainsString('<bdi>2,500 stars</bdi>', $html);
        $this->assertStringNotContainsString('data-order-transfers', $html);
        $failed = self::order(['method' => 'stars', 'currency' => 'XTR', 'price' => 2500, 'credit_applied_cents' => 0, 'due' => 2500, 'invoices' => [],
            'stars' => ['stars' => 2500, 'link' => null, 'link_state' => 'failed'],
            'actions' => ['cancel' => true, 'remainder' => false, 'claim' => false, 'stars_link' => true]]);
        $retry = $this->render('ranks.order', ['order' => $failed, 'invoice' => null, 'qr' => null, 'statusUrl' => 'http://127.0.0.1/x', 'remainderNetworks' => [], 'claims' => 0]);
        $this->assertStringContainsString('the payment link could not be created.', $retry);
        $this->assertStringContainsString('<form method="post" action="http://127.0.0.1/ranks/orders/'.self::REF.'/stars-link" class="form">', $retry);
        $this->assertStringNotContainsString('data-stars-link', $retry);
    }

    public function test_settled_orders_tell_the_outcome_and_underpaid_ones_offer_the_rest(): void
    {
        $paid = self::order(['state' => 'fulfilled', 'settled_at' => '2026-11-03T09:20:00Z', 'funded' => 2200, 'due' => 0, 'seconds_left' => 0,
            'invoices' => [self::invoice(['state' => 'paid'])], 'actions' => ['cancel' => false, 'remainder' => false, 'claim' => false, 'stars_link' => false]]);
        $html = $this->render('ranks.order', ['order' => $paid, 'invoice' => $paid->latestInvoice(), 'qr' => null, 'statusUrl' => 'http://127.0.0.1/x', 'remainderNetworks' => [], 'claims' => 0]);
        $this->assertStringContainsString('[+] paid. your account is now elite.', $html);
        $this->assertStringNotContainsString('data-order-countdown', $html);
        $this->assertStringNotContainsString('id="pay-amount"', $html);
        $under = self::order(['state' => 'underpaid', 'funded' => 2140, 'due' => 60, 'seconds_left' => 0,
            'invoices' => [self::invoice(['state' => 'partial'])], 'actions' => ['cancel' => false, 'remainder' => true, 'claim' => false, 'stars_link' => false]]);
        $html = $this->render('ranks.order', [
            'order' => $under,
            'invoice' => $under->latestInvoice(),
            'qr' => null,
            'statusUrl' => 'http://127.0.0.1/x',
            'remainderNetworks' => [['code' => 'tron', 'name' => 'TRON', 'assets' => ['TRX', 'USDT']]],
            'claims' => 0,
        ]);
        $this->assertStringContainsString('we received $21.40 of $22.00, so $0.60 is missing.', $html);
        $this->assertStringContainsString('<form method="post" action="http://127.0.0.1/ranks/orders/'.self::REF.'/remainder" class="form narrow">', $html);
        $this->assertStringContainsString('<option value="tron" selected>TRON (TRX, USDT)</option>', $html);
        $this->assertStringContainsString('<option value="USDT" selected>USDT</option>', $html);
    }

    public function test_paste_forms_carry_the_tier_cap_and_explain_tier_refusals(): void
    {
        $html = view('paste.partials.tier-limits', ['fieldsMeta' => ['content' => ['limit' => 1_048_576], 'expiry' => ['allowed' => ['10m', '1y']]]])->render();
        $this->assertStringContainsString('the text is longer than your rank allows (1 MB).', $html);
        $this->assertStringContainsString('that time needs a paid rank. pick a shorter one.', $html);
        $this->assertSame(2, mb_substr_count($html, '<a href="http://127.0.0.1/ranks">[&nbsp;ranks&nbsp;]</a>'));
        $this->assertSame('', trim(view('paste.partials.tier-limits', ['fieldsMeta' => ['content' => ['limit' => '9']]])->render()));
    }

    /**
     * @param  view-string  $view
     * @param  array<string, mixed>  $data
     */
    private function render(string $view, array $data): string
    {
        return view($view, $data + ['errors' => new ViewErrorBag])->render();
    }

    /** @param list<string> $external */
    private function assertNoQueryStrings(string $html, array $external = []): void
    {
        preg_match_all('#(?:href|action|formaction)="([^"]*)"#', $html, $links);
        foreach ($links[1] as $link) {
            foreach ($external as $prefix) {
                if (str_starts_with($link, $prefix)) {
                    continue 2;
                }
            }
            $this->assertStringNotContainsString('?', $link);
        }
    }

    /** @return list<RankTier> */
    private static function tiers(): array
    {
        $quota = static fn (int $q, int $w = 3600): array => ['q' => $q, 'w' => $w, 'b' => 5];
        $api = static fn (int $create): array => ['paste_create' => $quota($create), 'paste_read' => $quota(600, 60), 'list' => $quota(120, 60), 'search' => $quota(30, 60), 'paste_edit' => $quota(60)];

        return RankTier::listFrom(['tiers' => [
            ['tier' => 'guest', 'content_bytes' => 524_288, 'expiries' => ['10m', '1h', '1d', '1w', '1M'], 'default_expiry' => '1M', 'pow' => 'required', 'paste_create' => $quota(20), 'revisions' => 0, 'collections' => 0, 'collection_items' => 0, 'api' => null, 'bio_chars' => 0, 'pins' => 0],
            ['tier' => 'user', 'content_bytes' => 1_048_576, 'expiries' => ['10m', '1h', '1d', '1w', '1M', '1y'], 'default_expiry' => '1y', 'pow' => 'required', 'paste_create' => $quota(60), 'revisions' => 20, 'collections' => 20, 'collection_items' => 100, 'api' => $api(120), 'bio_chars' => 0, 'pins' => 0],
            ['tier' => 'rich', 'content_bytes' => 1_572_864, 'expiries' => ['never', '10m', '1h', '1d', '1w', '1M', '1y'], 'default_expiry' => 'never', 'pow' => 'none', 'paste_create' => $quota(150), 'revisions' => 50, 'collections' => 50, 'collection_items' => 250, 'api' => $api(300), 'bio_chars' => 0, 'pins' => 0],
            ['tier' => 'elite', 'content_bytes' => 2_097_152, 'expiries' => ['never', '10m', '1h', '1d', '1w', '1M', '1y'], 'default_expiry' => 'never', 'pow' => 'none', 'paste_create' => $quota(300), 'revisions' => 100, 'collections' => 100, 'collection_items' => 500, 'api' => $api(600), 'bio_chars' => 500, 'pins' => 5],
        ]]);
    }

    /** @return list<array<string, mixed>> */
    private static function products(bool $signedIn, string $rank = 'none'): array
    {
        $offer = static fn (string $code, int $cents, bool $allowed): array => [
            'code' => $code,
            'rank_to' => $code === 'rich' ? 'rich' : 'elite',
            'usd_cents' => $cents,
            'stars' => $cents,
            'offered' => $signedIn && $allowed,
            'reason' => $signedIn ? ($allowed ? null : 'rank_not_eligible') : 'account_required',
        ];

        return [$offer('rich', 1000, $rank === 'none'), $offer('elite', 2500, $rank === 'none'), $offer('upgrade', 1500, $rank === 'rich')];
    }

    /** @return array<string, mixed> */
    private static function account(string $rank, bool $frozen = false): array
    {
        return ['rank' => $rank, 'credit_cents' => 300, 'open_orders' => 0, 'frozen' => $frozen];
    }

    /** @param array<string, mixed> $overrides */
    private static function catalog(array $overrides = []): PayCatalog
    {
        $asset = static fn (string $code, int $decimals, int $min, int $minutes): array => ['code' => $code, 'decimals' => $decimals, 'enabled' => true, 'min_cents' => $min, 'confirm_minutes' => $minutes];

        return PayCatalog::from(Reader::pay(array_replace([
            'price_version' => 1,
            'products' => self::products(true),
            'methods' => [
                'crypto' => ['enabled' => true, 'networks' => [
                    ['code' => 'tron', 'state' => 'ok', 'assets' => [$asset('TRX', 6, 100, 2), $asset('USDT', 6, 100, 2)]],
                    ['code' => 'bitcoin', 'state' => 'ok', 'assets' => [$asset('BTC', 8, 500, 30)]],
                    ['code' => 'ethereum', 'state' => 'down', 'assets' => [$asset('ETH', 18, 500, 15)]],
                ]],
                'stars' => ['enabled' => true],
                'credit' => ['enabled' => true],
            ],
            'account' => self::account('none'),
        ], $overrides), 'catalog'));
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    private static function invoice(array $overrides = []): array
    {
        return array_replace([
            'seq' => 1, 'network' => 'tron', 'asset' => 'USDT', 'decimals' => 6, 'address' => self::TRON, 'amount' => '22000213', 'amount_text' => '22.000213',
            'due_cents' => 2200, 'ton_comment' => null, 'sol_reference' => null, 'payment_uri' => null, 'state' => 'confirming',
            'created_at' => '2026-11-03T09:00:00Z', 'expires_at' => '2026-11-03T09:30:00Z', 'seconds_left' => 1781,
            'transfers' => [['txid' => self::TXID, 'amount' => '22000213', 'amount_text' => '22.000213', 'state' => 'seen', 'confirmations' => 7, 'needed' => 19, 'first_seen_at' => '2026-11-03T09:01:00Z']],
        ], $overrides);
    }

    /** @param array<string, mixed> $overrides */
    private static function order(array $overrides = []): PayOrder
    {
        return PayOrder::from(Reader::pay(array_replace([
            'ref' => self::REF, 'product' => 'elite', 'rank_from' => 'none', 'rank_to' => 'elite', 'method' => 'crypto', 'origin' => 'site', 'currency' => 'USD',
            'price' => 2500, 'credit_applied_cents' => 300, 'funded' => 0, 'due' => 2200, 'state' => 'open',
            'created_at' => '2026-11-03T09:00:00Z', 'expires_at' => '2026-11-03T09:30:00Z', 'seconds_left' => 1781, 'settled_at' => null,
            'invoices' => [self::invoice()], 'stars' => null, 'review' => null,
            'actions' => ['cancel' => false, 'remainder' => false, 'claim' => true, 'stars_link' => false],
        ], $overrides), 'order'));
    }
}
