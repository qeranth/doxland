@use('App\View\Format')
@use('App\View\Money')
@use('App\View\Networks')
@extends('layouts.site')

@section('title', __('admin.payments.transfers.detail').' - '.__('admin.title'))
@section('robots', 'noindex, nofollow')

@push('scripts')
@vite('resources/ts/entries/admin.ts')
@endpush

@section('content')
<div class="panel">
@include('admin.partials.head', ['section' => 'payments'])
@include('admin.payments.partials.nav', ['paymentSection' => 'transfers'])
<h3>{{ __('admin.payments.transfers.detail') }}</h3>
<p class="actions"><a href="{{ url('/admin/payments/transfers') }}">[&nbsp;{{ __('admin.payments.transfers.back') }}&nbsp;]</a></p>
<x-table :caption="__('admin.payments.transfers.detail')" class="kv">
<tbody>
<tr><th scope="row">{{ __('admin.payments.columns.network') }}</th><td><bdi dir="ltr">{{ Networks::label($transfer->network, $transfer->asset) }} · {{ Networks::asset($transfer->asset) }}</bdi></td></tr>
<tr><th scope="row">{{ __('admin.payments.columns.tx') }}</th><td><code class="wrap-any">{{ $transfer->txid }}</code></td></tr>
<tr><th scope="row">{{ __('admin.payments.columns.amount') }}</th><td><code>{{ Money::amountText($transfer->amountText) }}</code> {{ Networks::asset($transfer->asset) }} <span class="meta">(<code>{{ $transfer->amount }}</code> {{ __('admin.payments.transfers.atomic') }})</span></td></tr>
<tr><th scope="row">{{ __('admin.payments.columns.value') }}</th><td>@if ($transfer->valueCents !== null)<bdi>{{ Money::usd($transfer->valueCents) }}</bdi>@else<span class="meta">{{ __('admin.payments.transfers.not_valued') }}</span>@endif</td></tr>
<tr><th scope="row">{{ __('admin.payments.columns.state') }}</th><td>{{ __('public.order.transfer_states.'.$transfer->state) }} · {{ __('admin.payments.matches.'.$transfer->match) }} · {{ Format::fraction($transfer->confirmations, $transfer->needed) }}</td></tr>
<tr><th scope="row">{{ __('admin.payments.transfers.to') }}</th><td><code class="wrap-any">{{ $transfer->toAddress }}</code></td></tr>
@if ($transfer->memo !== null)
<tr><th scope="row">{{ __('public.order.comment') }}</th><td><code class="wrap-any">{{ $transfer->memo }}</code></td></tr>
@endif
@if ($transfer->reference !== null)
<tr><th scope="row">{{ __('admin.payments.order.reference') }}</th><td><code class="wrap-any">{{ $transfer->reference }}</code></td></tr>
@endif
<tr><th scope="row">{{ __('admin.payments.transfers.block') }}</th><td>@if ($transfer->blockHeight !== null)<code>{{ $transfer->blockHeight }}</code> <code class="wrap-any" title="{{ $transfer->blockHash }}">{{ $transfer->blockHash }}</code>@if ($transfer->blockTime !== null) <span class="meta">{{ Format::timeTag($transfer->blockTime) }}</span>@endif @else<span class="meta">{{ __('admin.payments.transfers.unconfirmed') }}</span>@endif</td></tr>
<tr><th scope="row">{{ __('admin.payments.columns.seen') }}</th><td>{{ Format::timeTag($transfer->firstSeenAt) }}</td></tr>
<tr><th scope="row">{{ __('admin.payments.transfers.order') }}</th><td>@if ($transfer->orderRef !== null)<a href="{{ url('/admin/payments/orders/'.rawurlencode($transfer->orderRef)) }}"><code>{{ Money::ref($transfer->orderRef) }}</code></a>@if ($transfer->invoiceSeq !== null) <span class="meta">{{ __('admin.payments.order.invoice', ['seq' => Format::number($transfer->invoiceSeq)]) }}</span>@endif @else<span class="meta">{{ __('admin.payments.transfers.unmatched') }}</span>@endif</td></tr>
</tbody>
</x-table>
@if ($transfer->reviewItems !== [])
<h3>{{ __('admin.payments.order.review_items') }}</h3>
<ul class="list">
@foreach ($transfer->reviewItems as $item)
<li><a href="{{ url('/admin/payments/review/'.rawurlencode($item->id)) }}">{{ __('admin.payments.review_kinds.'.$item->kind) }}</a> <span class="meta">· {{ __('admin.payments.review_states.'.$item->state) }} · {{ Format::timeTag($item->createdAt) }}</span></li>
@endforeach
</ul>
@endif
</div>
@endsection
