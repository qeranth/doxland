@use('App\View\Money')
@use('App\View\When')
@if ($items !== [])
<ol class="acct-rows" aria-label="{{ __('account.rank.orders') }}">
@foreach ($items as $summary)
<li class="acct-line"><span><a href="{{ route('ranks.order', ['ref' => $summary->ref]) }}"><code dir="ltr">{{ Money::ref($summary->ref) }}</code></a> · {{ __('public.order.products.'.$summary->product) }} · {{ __('public.order.methods.'.$summary->method) }} · <bdi>{{ $summary->currency === 'XTR' ? Money::stars($summary->price) : Money::usd($summary->price) }}</bdi> · <span @class(['tag-danger' => in_array($summary->state, ['underpaid', 'reversed'], true)])>{{ __('account.rank.order_states.'.$summary->state) }}</span> <span class="meta">· {{ When::html($summary->createdAt) }}</span></span></li>
@endforeach
</ol>
@else
<x-empty :text="__('account.rank.no_orders')" />
@endif
