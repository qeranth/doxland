@extends('layouts.site')

@section('title', __('account.rank.credit_history'))

@section('content')
<div class="panel">
@include('account.partials.head', ['section' => 'rank'])
<h3>{{ __('account.rank.credit_history') }}</h3>
<p class="actions"><a href="{{ route('account.rank') }}">[&nbsp;{{ __('account.rank.back') }}&nbsp;]</a></p>
<p class="hint">{{ __('account.rank.credit_hint') }}</p>
@include('account.partials.rank-credit', ['items' => $items])
<x-pager :next="$next" :first="request()->routeIs('account.rank.credit.after') ? route('account.rank.credit') : null" />
</div>
@endsection
