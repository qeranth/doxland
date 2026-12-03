@use('App\View\Format')
@use('App\View\Money')
@use('App\View\Networks')
@extends('layouts.site')

@section('title', __('admin.payments.review.item_title').' - '.__('admin.title'))
@section('robots', 'noindex, nofollow')

@push('scripts')
@vite('resources/ts/entries/admin.ts')
@endpush

@php
    $names = $usernames ?? [];
    $order = $item->order;
    $transfer = $item->transfer;
    $openItem = in_array($item->state, ['open', 'waiting_customer'], true);
    $allowed = $openItem ? $item->allowed : [];
    $chosenAction = old('action');
    $orderAmount = static fn (int $value): string => $order !== null && $order->currency === 'XTR' ? Money::stars($value) : Money::usd($value);
    $effects = [];
    foreach ($allowed as $action) {
        $effects[$action] = match (true) {
            $action === 'accept_shortfall' && $order !== null => __('admin.payments.effects.accept_shortfall', ['amount' => $orderAmount($order->due)]),
            $action === 'to_credit' && $transfer !== null && $transfer->valueCents !== null => __('admin.payments.effects.to_credit', ['amount' => Money::usd($transfer->valueCents)]),
            $action === 'to_credit' && $order !== null => __('admin.payments.effects.to_credit', ['amount' => $orderAmount($order->funded)]),
            $action === 'to_credit' => __('admin.payments.effects.to_credit_typed'),
            $action === 'accept_shortfall' => __('admin.payments.effects.accept_shortfall_plain'),
            default => __('admin.payments.effects.'.$action),
        };
    }
    $detailText = [];
    foreach ($item->details as $key => $value) {
        $detailText[] = $key.'='.json_encode($value, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE);
    }
@endphp

@section('content')
<div class="panel">
@include('admin.partials.head', ['section' => 'payments'])
@include('admin.payments.partials.nav', ['paymentSection' => 'review'])
<h3>{{ __('admin.payments.review.item_title') }}</h3>
<p class="actions"><a href="{{ $openItem ? url('/admin/payments/review') : url('/admin/payments/review/status/'.rawurlencode($item->state)) }}">[&nbsp;{{ __('admin.payments.review.back') }}&nbsp;]</a></p>
<p class="status-line">{{ __('admin.payments.columns.kind') }}: <strong>{{ __('admin.payments.review_kinds.'.$item->kind) }}</strong> · {{ __('admin.payments.review_states.'.$item->state) }} · {{ Format::timeTag($item->createdAt) }}</p>
<p class="hint">{{ __('admin.payments.review_hints.'.$item->kind) }}</p>
<x-table :caption="__('admin.payments.review.item_title')" class="kv">
<tbody>
@if ($order !== null)
<tr><th scope="row">{{ __('admin.payments.transfers.order') }}</th><td><a href="{{ url('/admin/payments/orders/'.rawurlencode($order->ref)) }}"><code>{{ Money::ref($order->ref) }}</code></a> · @include('admin.payments.partials.user', ['userId' => $order->userId, 'names' => $names]) · {{ __('public.order.products.'.$order->product) }} · @include('admin.payments.partials.order-state', ['state' => $order->state]) · <bdi>{{ __('public.order.due', ['amount' => $orderAmount($order->due)]) }}</bdi> · <bdi>{{ __('admin.payments.review.funded', ['amount' => $orderAmount($order->funded)]) }}</bdi></td></tr>
@endif
@if ($transfer !== null)
<tr><th scope="row">{{ __('admin.payments.columns.transfer') }}</th><td><span class="nowrap">{{ Networks::name($transfer->network) }}</span> <span class="nowrap" dir="ltr"><code>{{ Money::amountText($transfer->amountText) }}</code> {{ Networks::asset($transfer->asset) }}</span>@if ($transfer->valueCents !== null) · <bdi>{{ Money::usd($transfer->valueCents) }}</bdi>@endif · <a href="{{ url('/admin/payments/transfers/'.rawurlencode($transfer->id)) }}"><code class="wrap-any">{{ $transfer->txid }}</code></a> · {{ __('public.order.transfer_states.'.$transfer->state) }}@if ($transfer->blockTime !== null) {{ Format::timeTag($transfer->blockTime) }}@endif</td></tr>
@endif
@if ($item->starsPayment !== null)
<tr><th scope="row">{{ __('admin.payments.methods.stars') }}</th><td><a href="{{ url('/admin/payments/stars/'.rawurlencode($item->starsPayment->id)) }}"><bdi>{{ Money::stars($item->starsPayment->stars) }}</bdi></a> · {{ __('admin.payments.stars_states.'.$item->starsPayment->state) }}</td></tr>
@endif
@if ($detailText !== [])
<tr><th scope="row">{{ __('admin.payments.review.details') }}</th><td><span class="meta wrap-any" dir="ltr">{{ implode(' ', $detailText) }}</span></td></tr>
@endif
@if ($item->resolution !== null)
<tr><th scope="row">{{ __('admin.payments.review.resolution') }}</th><td>{{ __('admin.payments.resolutions.'.$item->resolution) }}@if ($item->resolvedAt !== null) · {{ Format::timeTag($item->resolvedAt) }}@endif @if ($item->resolvedBy !== null) · @include('admin.payments.partials.user', ['userId' => $item->resolvedBy, 'names' => $names])@endif @if (($item->resolutionReason ?? '') !== '')<br><bdi class="pre-wrap">{{ $item->resolutionReason }}</bdi>@endif</td></tr>
@endif
</tbody>
</x-table>

@if ($item->suggestions !== [])
<h3>{{ __('admin.payments.review.suggestions') }}</h3>
<x-table :rows="count($item->suggestions)" :caption="__('admin.payments.review.suggestions')" class="stack">
<thead>
<tr>
<th scope="col" class="shrink">{{ __('admin.payments.columns.ref') }}</th>
<th scope="col">{{ __('admin.payments.columns.user') }}</th>
<th scope="col" class="shrink">{{ __('admin.payments.columns.state') }}</th>
<th scope="col" class="shrink num">{{ __('admin.payments.review.due') }}</th>
<th scope="col" class="shrink num">{{ __('admin.payments.review.would_credit') }}</th>
<th scope="col" class="shrink">{{ __('admin.payments.columns.match') }}</th>
</tr>
</thead>
<tbody>
@foreach ($item->suggestions as $suggestion)
<tr>
<td class="nowrap" data-label="{{ __('admin.payments.columns.ref') }}"><span class="v"><a href="{{ url('/admin/payments/orders/'.rawurlencode($suggestion->orderRef)) }}"><code>{{ Money::ref($suggestion->orderRef) }}</code></a></span></td>
<td class="nowrap" data-label="{{ __('admin.payments.columns.user') }}"><span class="v">@include('admin.payments.partials.user', ['userId' => $suggestion->userId, 'names' => $names])</span></td>
<td class="nowrap" data-label="{{ __('admin.payments.columns.state') }}"><span class="v">@include('admin.payments.partials.order-state', ['state' => $suggestion->state])</span></td>
<td class="num nowrap" data-label="{{ __('admin.payments.review.due') }}"><span class="v"><bdi>{{ Money::usd($suggestion->dueCents) }}</bdi></span></td>
<td class="num nowrap" data-label="{{ __('admin.payments.review.would_credit') }}"><span class="v">@if ($suggestion->valueCents !== null)<bdi>{{ Money::usd($suggestion->valueCents) }}</bdi>@else<span class="meta">-</span>@endif</span></td>
<td class="nowrap" data-label="{{ __('admin.payments.columns.match') }}"><span class="v">{{ __('admin.payments.suggestion_matches.'.$suggestion->match) }}</span></td>
</tr>
@endforeach
</tbody>
</x-table>
@endif

@if ($allowed !== [])
<fieldset class="zone zone-danger" id="resolve">
<legend><h3>{{ __('admin.payments.review.resolve') }}</h3></legend>
<form method="post" action="{{ url('/admin/payments/review/'.rawurlencode($item->id).'/resolve') }}" class="pform">
@csrf
<button type="submit" class="sr-only" disabled tabindex="-1" aria-hidden="true"></button>
<fieldset class="choices">
<legend>{{ __('admin.payments.review.action') }}</legend>
@foreach ($allowed as $action)
<label class="check choice"><input type="radio" name="action" value="{{ $action }}" required @checked($chosenAction === $action || count($allowed) === 1)><span>{{ __('admin.payments.resolutions.'.$action) }}</span> <span class="meta">{{ $effects[$action] }}</span></label>
@endforeach
</fieldset>
<div class="fields">
@if (in_array('credit_order', $allowed, true))
<label for="resolve-order">{{ __('admin.payments.review.order_ref') }}</label>
<div class="ctl">
<input type="text" id="resolve-order" name="order_ref" maxlength="19" pattern="[0-9a-hjkmnp-tv-zA-HJKMNP-TV-Z\-]{16,19}" list="resolve-order-refs" autocomplete="off" autocapitalize="off" spellcheck="false" dir="ltr" class="code-input" value="{{ old('order_ref', $item->suggestions[0]->orderRef ?? '') }}" aria-describedby="resolve-order-hint">
<datalist id="resolve-order-refs">
@foreach ($item->suggestions as $suggestion)
<option value="{{ $suggestion->orderRef }}">{{ Money::ref($suggestion->orderRef) }}</option>
@endforeach
</datalist>
<x-field-error :messages="$errors->get('order_ref')" />
<span class="hint" id="resolve-order-hint">{{ __('admin.payments.review.order_ref_hint') }}</span>
</div>
@endif
@if (in_array('to_credit', $allowed, true))
<label for="resolve-username">{{ __('admin.payments.review.username') }}</label>
<div class="ctl">
<input type="text" id="resolve-username" name="username" maxlength="24" pattern="[a-z0-9_]{3,24}" autocomplete="off" autocapitalize="off" spellcheck="false" dir="ltr" value="{{ old('username', $order !== null ? ($names[$order->userId] ?? '') : '') }}" aria-describedby="resolve-username-hint">
<x-field-error :messages="$errors->get('username')" />
<span class="hint" id="resolve-username-hint">{{ __('admin.payments.review.username_hint') }}</span>
</div>
@endif
@if ($item->kind === 'unattributed' && in_array('to_credit', $allowed, true))
<label for="resolve-value">{{ __('admin.payments.review.value_usd') }}</label>
<div class="ctl">
<input type="text" id="resolve-value" name="value_usd" maxlength="10" pattern="[0-9]{1,6}(\.[0-9]{2})?" inputmode="decimal" autocomplete="off" dir="ltr" class="code-input" value="{{ old('value_usd') }}" aria-describedby="resolve-value-hint">
<x-field-error :messages="$errors->get('value_usd')" />
<span class="hint" id="resolve-value-hint">{{ __('admin.payments.review.value_hint') }}</span>
</div>
@endif
@if (in_array('refunded', $allowed, true))
<p class="after hint">{{ __('admin.payments.review.refund_hint') }}</p>
@include('admin.payments.partials.refund-fields', ['prefix' => 'resolve-refund', 'fieldPrefix' => 'refund_', 'required' => false, 'network' => $transfer?->network, 'asset' => $transfer?->asset])
@endif
@include('admin.partials.reason', ['prefix' => 'resolve'])
@include('admin.partials.stepup-code', ['prefix' => 'resolve'])
<div class="after acts"><x-button danger data-confirm="{{ __('admin.payments.review.confirm') }}">{{ __('admin.payments.review.resolve') }}</x-button></div>
</div>
</form>
</fieldset>
<p class="hint">{{ __('admin.common.reauth_hint') }}</p>
@elseif ($openItem)
<p class="meta">{{ __('admin.payments.review.no_actions') }}</p>
@endif
</div>
@endsection
