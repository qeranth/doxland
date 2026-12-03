@use('App\View\Format')
@use('App\View\Money')
@use('App\View\Networks')
@extends('layouts.site')

@section('title', __('admin.payments.order.title', ['ref' => Money::ref($order->ref)]).' - '.__('admin.title'))
@section('robots', 'noindex, nofollow')

@push('scripts')
@vite('resources/ts/entries/admin.ts')
@endpush

@php
    $names = $usernames ?? [];
    $amount = static fn (int $value): string => $order->currency === 'XTR' ? Money::stars($value) : Money::usd($value);
    $refundable = ($forms['refund'] ?? false) === true;
@endphp

@section('content')
<div class="panel">
@include('admin.partials.head', ['section' => 'payments'])
@include('admin.payments.partials.nav', ['paymentSection' => 'orders'])
<h3>{{ __('admin.payments.order.heading') }} <code>{{ Money::ref($order->ref) }}</code></h3>
<p class="actions"><a href="{{ url('/admin/payments/orders') }}">[&nbsp;{{ __('admin.payments.orders.back') }}&nbsp;]</a></p>
<x-table :caption="__('admin.payments.order.heading')" class="kv">
<tbody>
<tr><th scope="row">{{ __('admin.payments.columns.user') }}</th><td>@include('admin.payments.partials.user', ['userId' => $order->userId, 'names' => $names])</td></tr>
<tr><th scope="row">{{ __('admin.payments.columns.product') }}</th><td>{{ __('public.order.products.'.$order->product) }} <span class="meta">({{ __('admin.payments.order.rank_change', ['from' => __('admin.payments.ranks.'.$order->rankFrom), 'to' => __('admin.payments.ranks.'.$order->rankTo)]) }})</span></td></tr>
<tr><th scope="row">{{ __('admin.payments.columns.method') }}</th><td>{{ __('admin.payments.methods.'.$order->method) }} <span class="meta">· {{ __('admin.payments.origins.'.$order->origin) }}</span></td></tr>
<tr><th scope="row">{{ __('admin.payments.columns.state') }}</th><td>@include('admin.payments.partials.order-state', ['state' => $order->state])@if ($order->review !== null) <span class="meta">· {{ __('admin.payments.review_kinds.'.$order->review->kind) }} ({{ __('admin.payments.review_states.'.$order->review->state) }})</span>@endif</td></tr>
<tr><th scope="row">{{ __('admin.payments.columns.price') }}</th><td><bdi>{{ $amount($order->price) }}</bdi>@if ($order->creditAppliedCents > 0) <span class="meta">· {{ __('public.order.credit_applied', ['amount' => Money::usd($order->creditAppliedCents)]) }}</span>@endif</td></tr>
<tr><th scope="row">{{ __('admin.payments.order.funded') }}</th><td><bdi>{{ $amount($order->funded) }}</bdi> <span class="meta">· {{ __('public.order.due', ['amount' => $amount($order->due)]) }}</span></td></tr>
<tr><th scope="row">{{ __('admin.payments.columns.created') }}</th><td>{{ Format::timeTag($order->createdAt) }} <span class="meta">· {{ Format::rich('admin.payments.order.expires', ['time' => Format::timeTag($order->expiresAt)]) }}</span></td></tr>
<tr><th scope="row">{{ __('admin.payments.order.settled') }}</th><td>@if ($order->settledAt !== null){{ Format::timeTag($order->settledAt) }}@else<span class="meta">-</span>@endif</td></tr>
@if ($order->stars !== null)
<tr><th scope="row">{{ __('admin.payments.methods.stars') }}</th><td><bdi>{{ Money::stars($order->stars->stars) }}</bdi> <span class="meta">· {{ __('admin.payments.order.link_states.'.$order->stars->linkState) }}</span></td></tr>
@endif
</tbody>
</x-table>

@foreach ($order->invoices as $invoice)
<h3>{{ __('admin.payments.order.invoice', ['seq' => Format::number($invoice->seq)]) }}</h3>
<x-table :caption="__('admin.payments.order.invoice', ['seq' => Format::number($invoice->seq)])" class="kv">
<tbody>
<tr><th scope="row">{{ __('admin.payments.columns.network') }}</th><td><bdi dir="ltr">{{ Networks::label($invoice->network, $invoice->asset) }} · {{ Networks::asset($invoice->asset) }}</bdi></td></tr>
<tr><th scope="row">{{ __('admin.payments.order.amount') }}</th><td><code>{{ Money::amountText($invoice->amountText) }}</code> <span class="meta">· {{ __('admin.payments.order.due_cents', ['amount' => Money::usd($invoice->dueCents)]) }}</span></td></tr>
<tr><th scope="row">{{ __('admin.payments.order.address') }}</th><td><code class="wrap-any">{{ $invoice->address }}</code></td></tr>
@if ($invoice->tonComment !== null)
<tr><th scope="row">{{ __('public.order.comment') }}</th><td><code>{{ $invoice->tonComment }}</code></td></tr>
@endif
@if ($invoice->solReference !== null)
<tr><th scope="row">{{ __('admin.payments.order.reference') }}</th><td><code class="wrap-any">{{ $invoice->solReference }}</code></td></tr>
@endif
<tr><th scope="row">{{ __('admin.payments.columns.state') }}</th><td>{{ __('public.order.invoice_states.'.$invoice->state) }} <span class="meta">· {{ Format::timeTag($invoice->createdAt) }} → {{ Format::timeTag($invoice->expiresAt) }}</span></td></tr>
</tbody>
</x-table>
@include('admin.payments.partials.transfers', ['transfers' => $invoice->transfers, 'network' => $invoice->network, 'asset' => $invoice->asset])
@endforeach

@if ($order->claims !== [])
<h3>{{ __('admin.payments.order.claims') }}</h3>
<x-table :rows="count($order->claims)" :caption="__('admin.payments.order.claims')" class="stack">
<thead>
<tr>
<th scope="col" class="shrink">{{ __('admin.payments.columns.network') }}</th>
<th scope="col">{{ __('admin.payments.columns.tx') }}</th>
<th scope="col" class="shrink">{{ __('admin.payments.columns.outcome') }}</th>
<th scope="col" class="shrink">{{ __('admin.payments.columns.created') }}</th>
</tr>
</thead>
<tbody>
@foreach ($order->claims as $claim)
<tr>
<td class="nowrap" data-label="{{ __('admin.payments.columns.network') }}"><span class="v">{{ Networks::name($claim->network) }}</span></td>
<td data-label="{{ __('admin.payments.columns.tx') }}"><span class="v"><code class="wrap-any">{{ $claim->txid }}</code></span></td>
<td class="nowrap" data-label="{{ __('admin.payments.columns.outcome') }}"><span class="v">{{ __('admin.payments.claim_outcomes.'.($claim->outcome ?? 'pending')) }}</span></td>
<td class="nowrap" data-label="{{ __('admin.payments.columns.created') }}"><span class="v">{{ Format::timeTag($claim->createdAt) }}</span></td>
</tr>
@endforeach
</tbody>
</x-table>
@endif

@if ($order->reviewItems !== [])
<h3>{{ __('admin.payments.order.review_items') }}</h3>
<ul class="list">
@foreach ($order->reviewItems as $item)
<li><a href="{{ url('/admin/payments/review/'.rawurlencode($item->id)) }}">{{ __('admin.payments.review_kinds.'.$item->kind) }}</a> <span class="meta">· {{ __('admin.payments.review_states.'.$item->state) }} · {{ Format::timeTag($item->createdAt) }}</span></li>
@endforeach
</ul>
@endif

@if ($order->grants !== [])
<h3>{{ __('admin.payments.order.grants') }}</h3>
<ul class="list">
@foreach ($order->grants as $grant)
<li>{{ __('public.ranks.tiers.'.$grant->rank) }}<x-rank-badge :rank="$grant->rank" /> · {{ __('account.rank.grant_kinds.'.$grant->kind) }} · {{ Format::timeTag($grant->grantedAt) }}@if ($grant->revokedAt !== null) · <span class="tag-danger">{{ __('account.rank.revoked') }}</span> {{ Format::timeTag($grant->revokedAt) }} <span class="meta">{{ __('account.rank.revoke_kinds.'.($grant->revokeKind ?? 'admin')) }}</span>@endif</li>
@endforeach
</ul>
@endif

<h3>{{ __('admin.payments.ledger.title') }}</h3>
@include('admin.payments.partials.ledger', ['transactions' => $order->ledger])

@if ($order->audit !== [])
<h3>{{ __('admin.payments.order.audit') }}</h3>
@include('admin.payments.partials.audit-rows', ['entries' => $order->audit])
@endif

@if ($refundable)
<fieldset class="zone zone-danger">
<legend><h3>{{ __('admin.payments.refund.title') }}</h3></legend>
<p class="hint">{{ __('admin.payments.refund.crypto_hint', ['amount' => $amount($order->price)]) }}</p>
<form method="post" action="{{ url('/admin/payments/orders/'.rawurlencode($order->ref).'/refund') }}" class="pform">
@csrf
<div class="fields">
@include('admin.payments.partials.refund-fields', ['prefix' => 'refund'])
@include('admin.partials.reason', ['prefix' => 'refund'])
@include('admin.partials.stepup-code', ['prefix' => 'refund'])
<div class="after acts"><x-button danger data-confirm="{{ __('admin.payments.refund.confirm', ['ref' => Money::ref($order->ref)]) }}">{{ __('admin.payments.refund.submit') }}</x-button></div>
</div>
</form>
</fieldset>
<p class="hint">{{ __('admin.common.reauth_hint') }}</p>
@endif
</div>
@endsection
