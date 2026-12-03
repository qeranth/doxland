@extends('layouts.site')

@section('title', __('admin.payments.ledger.title').' - '.__('admin.title'))
@section('robots', 'noindex, nofollow')

@push('scripts')
@vite('resources/ts/entries/admin.ts')
@endpush

@section('content')
<div class="panel">
@include('admin.partials.head', ['section' => 'payments'])
@include('admin.payments.partials.nav', ['paymentSection' => 'ledger'])
<h3>{{ __('admin.payments.ledger.title') }}</h3>
<p>{{ __('admin.payments.ledger.intro') }}</p>
<form method="post" action="{{ url('/admin/payments/ledger/verify') }}" class="pform">
@csrf
<div class="acts"><x-button>{{ __('admin.payments.invariants.run') }}</x-button><span class="status">{{ __('admin.common.reauth_hint') }}</span></div>
</form>
@include('admin.payments.partials.ledger', ['transactions' => $items])
<x-pager :next="$next" :first="request()->routeIs('admin.payments.ledger.after') ? url('/admin/payments/ledger') : null" />
</div>
@endsection
