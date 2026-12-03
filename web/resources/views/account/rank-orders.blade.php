@extends('layouts.site')

@section('title', __('account.rank.orders'))

@section('content')
<div class="panel">
@include('account.partials.head', ['section' => 'rank'])
<h3>{{ __('account.rank.orders') }}</h3>
<p class="actions"><a href="{{ route('account.rank') }}">[&nbsp;{{ __('account.rank.back') }}&nbsp;]</a></p>
@include('account.partials.rank-orders', ['items' => $items])
<x-pager :next="$next" :first="request()->routeIs('account.rank.orders.after') ? route('account.rank.orders') : null" />
</div>
@endsection
