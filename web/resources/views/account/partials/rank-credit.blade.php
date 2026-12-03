@use('App\View\Money')
@use('App\View\When')
@if ($items !== [])
<ol class="acct-rows" aria-label="{{ __('account.rank.credit_history') }}">
@foreach ($items as $entry)
<li class="acct-line"><span><bdi @class(['nowrap', 'tag-danger' => $entry->amountCents < 0])>{{ Money::signedUsd($entry->amountCents) }}</bdi> · {{ __('account.rank.credit_kinds.'.$entry->kind) }}@if ($entry->orderRef !== null) · <a href="{{ route('ranks.order', ['ref' => $entry->orderRef]) }}"><code dir="ltr">{{ Money::ref($entry->orderRef) }}</code></a>@endif <span class="meta">· {{ When::html($entry->at) }}</span></span></li>
@endforeach
</ol>
@else
<x-empty :text="__('account.rank.no_credit')" />
@endif
