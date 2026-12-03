@use('App\View\Format')
@use('App\View\Money')
@use('App\View\Networks')
@extends('layouts.site')

@php
    $amount = static fn (int $value): string => $order->currency === 'XTR' ? Money::stars($value) : Money::usd($value);
    $live = $order->state === 'open' && $order->secondsLeft > 0;
    $invoiceLive = $live && $invoice !== null && in_array($invoice->state, ['open', 'confirming'], true);
    $status = match ($order->state) {
        'open' => $invoice !== null && $invoice->state === 'confirming' ? 'confirming' : 'waiting',
        'fulfilled' => 'paid',
        default => $order->state,
    };
    $wallet = $invoiceLive ? $invoice->paymentUri : null;
    $starsLink = $order->stars?->link;
    $transfers = [];
    foreach ($order->invoices as $each) {
        foreach ($each->transfers as $transfer) {
            $transfers[] = ['invoice' => $each, 'transfer' => $transfer];
        }
    }
    $current = $invoice !== null ? $invoice->transfers : [];
    $seen = count(array_filter($current, static fn (object $transfer): bool => in_array($transfer->state, ['seen', 'final'], true)));
    $pending = null;
    foreach ($current as $transfer) {
        if ($transfer->state === 'seen' && $pending === null) {
            $pending = $transfer;
        }
    }
    $minutesLeft = intdiv(max(0, $order->secondsLeft) + 59, 60);
    $refresh = route('ranks.order', ['ref' => $order->ref]);
    $claimNetwork = $invoice?->network;
    $claimPattern = $claimNetwork !== null ? Networks::txidInput($claimNetwork) : null;
    $canClaim = $order->actions->claim && $claims > 0 && $claimPattern !== null;
@endphp

@section('title', __('public.order.title', ['ref' => Money::ref($order->ref)]))
@section('robots', 'noindex, nofollow')

@section('modules', 'order')

@section('content')
<div class="order" data-order data-status-url="{{ $statusUrl }}" data-state="{{ $order->state }}" data-seconds-left="{{ max(0, $order->secondsLeft) }}">
<h2>{{ __('public.order.heading') }} <code dir="ltr">{{ Money::ref($order->ref) }}</code></h2>
<p class="order-state"><span data-order-status role="status">{{ __('public.order.states.'.$status) }}</span>@if ($live) <span data-order-countdown>{{ trans_choice('public.order.minutes_left', $minutesLeft, ['count' => Format::number($minutesLeft)]) }}</span> <a href="{{ $refresh }}" class="nowrap">[&nbsp;{{ __('public.order.refresh') }}&nbsp;]</a>@endif</p>
<p class="meta"><bdi>{{ $order->product === 'upgrade' ? __('public.order.products.upgrade') : __('public.ranks.tiers.'.$order->rankTo) }}</bdi><x-rank-badge :rank="$order->rankTo" /> · <bdi>{{ $amount($order->price) }}</bdi>@if ($order->creditAppliedCents > 0) · <bdi>{{ __('public.order.credit_applied', ['amount' => Money::usd($order->creditAppliedCents)]) }}</bdi>@endif @if ($order->method === 'crypto' && ($order->creditAppliedCents > 0 || ($order->due > 0 && $order->due < $order->price))) · <bdi>{{ __('public.order.due', ['amount' => $amount($order->due)]) }}</bdi>@endif · <span class="nowrap">{{ __('public.order.methods.'.$order->method) }}</span></p>
@switch ($order->state)
@case('fulfilled')
<x-notice type="ok">{{ __('public.order.outcomes.fulfilled', ['rank' => __('public.ranks.tiers.'.$order->rankTo)]) }} <a href="{{ route('account.rank') }}">[&nbsp;{{ __('public.order.my_rank') }}&nbsp;]</a></x-notice>
@break
@case('underpaid')
<x-notice type="error">{{ __('public.order.outcomes.underpaid', ['funded' => $amount($order->funded), 'price' => $amount($order->price - $order->creditAppliedCents), 'due' => $amount($order->due)]) }}</x-notice>
@break
@case('review')
<x-notice type="info">{{ __('public.order.outcomes.review') }}</x-notice>
@break
@case('expired')
<x-notice type="info">{{ __('public.order.outcomes.expired') }} <a href="{{ route('ranks') }}">[&nbsp;{{ __('public.order.ranks') }}&nbsp;]</a></x-notice>
@break
@case('cancelled')
<x-notice type="info">{{ __('public.order.outcomes.cancelled') }}</x-notice>
@break
@case('credited')
<x-notice type="ok">{{ __('public.order.outcomes.credited', ['amount' => $amount($order->funded)]) }} <a href="{{ route('account.rank') }}">[&nbsp;{{ __('public.order.my_rank') }}&nbsp;]</a></x-notice>
@break
@case('refunded')
<x-notice type="info">{{ __('public.order.outcomes.refunded') }}</x-notice>
@break
@case('reversed')
<x-notice type="error">{{ __('public.order.outcomes.reversed') }}</x-notice>
@break
@endswitch

@if ($order->method === 'crypto' && $invoiceLive)
<div class="pay">
<x-table :caption="__('public.order.pay_caption')" class="pay-details">
<tbody>
<tr><th scope="row">{{ __('public.order.send_exactly') }}</th><td><span class="pay-value"><code dir="ltr" id="pay-amount">{{ Money::amountText($invoice->amountText) }}</code> <span dir="ltr">{{ Networks::asset($invoice->asset) }}</span></span> <button type="button" class="linkish" data-copy="#pay-amount" hidden><span class="w-set"><span data-label="copy">[&nbsp;{{ __('public.order.copy') }}&nbsp;]</span><span data-label="copied" aria-hidden="true">[&nbsp;{{ __('common.feedback.copied') }}&nbsp;]</span></span></button></td></tr>
<tr><th scope="row">{{ __('public.order.network') }}</th><td><bdi dir="ltr">{{ Networks::label($invoice->network, $invoice->asset) }}</bdi></td></tr>
<tr><th scope="row">{{ __('public.order.address') }}</th><td><code dir="ltr" id="pay-address" class="pay-address">{{ $invoice->address }}</code> <button type="button" class="linkish" data-copy="#pay-address" hidden><span class="w-set"><span data-label="copy">[&nbsp;{{ __('public.order.copy') }}&nbsp;]</span><span data-label="copied" aria-hidden="true">[&nbsp;{{ __('common.feedback.copied') }}&nbsp;]</span></span></button></td></tr>
@if ($invoice->tonComment !== null)
<tr><th scope="row">{{ __('public.order.comment') }}</th><td><code dir="ltr" id="pay-comment">{{ $invoice->tonComment }}</code> <strong class="tag-danger">{{ __('public.order.comment_required') }}</strong> <button type="button" class="linkish" data-copy="#pay-comment" hidden><span class="w-set"><span data-label="copy">[&nbsp;{{ __('public.order.copy') }}&nbsp;]</span><span data-label="copied" aria-hidden="true">[&nbsp;{{ __('common.feedback.copied') }}&nbsp;]</span></span></button></td></tr>
@endif
<tr><th scope="row">{{ __('public.order.window') }}</th><td><x-when :at="$invoice->expiresAt" :future="true" :focus="true" /></td></tr>
</tbody>
</x-table>
@if ($qr !== null)
<figure class="qr-box pay-qr">
<pre class="qr" dir="ltr" aria-hidden="true">{{ $qr->unicode() }}</pre>
<figcaption class="meta">{{ $wallet !== null ? __('public.order.qr_uri') : __('public.order.qr_address') }}</figcaption>
</figure>
@endif
</div>
@if ($wallet !== null)
<p class="actions"><a href="{{ $wallet }}" data-wallet-link>[&nbsp;{{ __('public.order.open_wallet') }}&nbsp;]</a></p>
@endif
@if ($invoice->tonComment !== null)
<p class="hint">{{ __('public.order.comment_hint') }}</p>
@endif
<p class="hint">{{ __('public.order.wallet_warning') }}</p>
@endif

@if ($order->method === 'crypto' && $invoice !== null)
<p class="order-state" data-order-confirmations @if ($seen === 0) hidden @endif>{{ trans_choice('public.order.seen', $seen, ['count' => Format::number($seen)]) }}@if ($pending !== null) · {{ Format::rich('public.order.confirming', ['progress' => Format::fraction(min($pending->confirmations, $pending->needed), $pending->needed)]) }}@endif</p>
@endif
@if ($order->method === 'crypto')
<section data-order-transfers @if ($transfers === []) hidden @endif aria-labelledby="transfers-title">
<h3 id="transfers-title">{{ __('public.order.transfers') }}</h3>
<x-table :rows="count($transfers)" :caption="__('public.order.transfers')" class="cards">
<thead>
<tr>
<th scope="col">{{ __('public.order.columns.tx') }}</th>
<th scope="col" class="shrink">{{ __('public.order.columns.amount') }}</th>
<th scope="col" class="shrink">{{ __('public.order.columns.state') }}</th>
<th scope="col" class="shrink">{{ __('public.order.columns.confirmations') }}</th>
<th scope="col" class="shrink">{{ __('public.order.columns.seen') }}</th>
</tr>
</thead>
<tbody>
@foreach ($transfers as ['invoice' => $each, 'transfer' => $transfer])
<tr>
<td data-label="{{ __('public.order.columns.tx') }}"><span class="v"><code dir="ltr" class="wrap-any">{{ $transfer->txid }}</code></span></td>
<td class="nowrap" data-label="{{ __('public.order.columns.amount') }}"><span class="v" dir="ltr"><code>{{ Money::amountText($transfer->amountText) }}</code> {{ Networks::asset($each->asset) }}</span></td>
<td class="nowrap" data-label="{{ __('public.order.columns.state') }}"><span class="v">{{ __('public.order.transfer_states.'.$transfer->state) }}</span></td>
<td class="nowrap" data-label="{{ __('public.order.columns.confirmations') }}"><span class="v">{{ Format::fraction(min($transfer->confirmations, $transfer->needed), $transfer->needed) }}</span></td>
<td class="nowrap" data-label="{{ __('public.order.columns.seen') }}"><span class="v"><x-when :at="$transfer->firstSeenAt" /></span></td>
</tr>
@endforeach
</tbody>
</x-table>
</section>
@endif

@if ($order->method === 'crypto' && count($order->invoices) > 1)
<h3>{{ __('public.order.invoices') }}</h3>
<x-table :rows="count($order->invoices)" :caption="__('public.order.invoices')" class="cards">
<thead>
<tr>
<th scope="col" class="shrink num">{{ __('public.order.columns.seq') }}</th>
<th scope="col">{{ __('public.order.columns.network') }}</th>
<th scope="col" class="shrink">{{ __('public.order.columns.amount') }}</th>
<th scope="col" class="shrink">{{ __('public.order.columns.state') }}</th>
</tr>
</thead>
<tbody>
@foreach ($order->invoices as $each)
<tr>
<td class="num" data-label="{{ __('public.order.columns.seq') }}"><span class="v">{{ Format::number($each->seq) }}</span></td>
<td data-label="{{ __('public.order.columns.network') }}"><span class="v" dir="ltr">{{ Networks::label($each->network, $each->asset) }}</span></td>
<td class="nowrap" data-label="{{ __('public.order.columns.amount') }}"><span class="v" dir="ltr"><code>{{ Money::amountText($each->amountText) }}</code> {{ Networks::asset($each->asset) }}</span></td>
<td class="nowrap" data-label="{{ __('public.order.columns.state') }}"><span class="v">{{ __('public.order.invoice_states.'.$each->state) }}</span></td>
</tr>
@endforeach
</tbody>
</x-table>
@endif

@if ($order->method === 'stars' && $order->stars !== null && $order->state === 'open')
@if ($starsLink !== null && $live)
<p class="actions"><a class="btn primary" href="{{ $starsLink }}" data-stars-link rel="noopener noreferrer">[&nbsp;{{ __('public.order.stars_pay') }}&nbsp;]</a><span class="meta">{{ __('public.order.stars_opens') }}</span><button type="button" class="linkish" data-copy="#stars-link" data-copy-toast="link" hidden><span class="w-set"><span data-label="copy">[&nbsp;{{ __('public.order.stars_copy') }}&nbsp;]</span><span data-label="copied" aria-hidden="true">[&nbsp;{{ __('common.feedback.copied') }}&nbsp;]</span></span></button></p>
<code class="share-url" id="stars-link" dir="ltr">{{ $starsLink }}</code>
@if ($qr !== null)
<figure class="qr-box pay-qr">
<pre class="qr" dir="ltr" aria-hidden="true">{{ $qr->unicode() }}</pre>
<figcaption class="meta">{{ __('public.order.qr_stars') }}</figcaption>
</figure>
@endif
<p class="hint">{{ __('public.order.stars_gift') }}</p>
@elseif ($order->stars->linkState === 'pending')
<x-notice type="info">{{ __('public.order.stars_pending') }} <a href="{{ $refresh }}">[&nbsp;{{ __('public.order.refresh') }}&nbsp;]</a></x-notice>
@elseif ($live)
<x-notice type="error">{{ __('public.order.stars_failed') }}</x-notice>
@endif
@if ($order->actions->starsLink)
<form method="post" action="{{ route('ranks.order.stars_link', ['ref' => $order->ref]) }}" class="form">
@csrf
<div class="submit"><x-button>{{ __('public.order.stars_retry') }}</x-button></div>
</form>
@endif
@endif

@if ($order->state === 'underpaid' && $order->actions->remainder && $remainderNetworks !== [])
<section aria-labelledby="remainder-title">
<h3 id="remainder-title">{{ __('public.order.remainder_title') }}</h3>
<p class="hint">{{ __('public.order.remainder_hint', ['due' => $amount($order->due)]) }}</p>
<form method="post" action="{{ route('ranks.order.remainder', ['ref' => $order->ref]) }}" class="form narrow">
@csrf
@include('ranks.partials.network-fields', ['networkList' => $remainderNetworks, 'prefix' => 'remainder', 'chosenNetwork' => old('network', $invoice?->network), 'chosenAsset' => old('asset', $invoice?->asset)])
<div class="submit"><x-button :primary="true">{{ __('public.order.remainder_submit') }}</x-button></div>
</form>
</section>
@endif

@if ($canClaim)
<details class="disclose">
<summary>[&nbsp;{{ __('public.order.claim_open') }}&nbsp;]</summary>
<form method="post" action="{{ route('ranks.order.claim', ['ref' => $order->ref]) }}" class="form narrow">
@csrf
<input type="hidden" name="network" value="{{ $claimNetwork }}">
<p class="hint">{{ __('public.order.claim_hint') }}</p>
<div class="field">
<label for="claim-txid">{{ __('public.order.claim_txid') }}</label>
<input type="text" id="claim-txid" name="txid" required minlength="43" maxlength="128" pattern="{{ $claimPattern }}" autocomplete="off" autocapitalize="off" spellcheck="false" dir="ltr" aria-describedby="claim-txid-hint @if ($errors->has('txid')) claim-txid-error @endif" @if ($errors->has('txid')) aria-invalid="true" @endif>
<x-field-error id="claim-txid-error" :messages="$errors->get('txid')" />
<span class="hint" id="claim-txid-hint">{{ __('public.order.claim_formats.'.$claimNetwork) }} · {{ trans_choice('public.order.claims_left', $claims, ['count' => Format::number($claims)]) }}</span>
</div>
<div class="submit"><x-button>{{ __('public.order.claim_submit') }}</x-button></div>
</form>
</details>
@endif

@if ($order->actions->cancel)
<details class="disclose">
<summary>[&nbsp;{{ __('public.order.cancel') }}&nbsp;]</summary>
<form method="post" action="{{ route('ranks.order.cancel', ['ref' => $order->ref]) }}" class="form narrow">
@csrf
<label class="check"><input type="checkbox" name="confirm" value="1" required>{{ __('public.order.cancel_confirm') }}</label>
<x-field-error :messages="$errors->get('confirm')" />
<div class="submit"><x-button :danger="true">{{ __('public.order.cancel') }}</x-button></div>
</form>
</details>
@endif
<p class="more"><a href="{{ route('account.rank') }}">[&nbsp;{{ __('public.order.my_rank') }}&nbsp;]</a> <a href="{{ route('ranks') }}">[&nbsp;{{ __('public.order.ranks') }}&nbsp;]</a></p>
</div>
@endsection
