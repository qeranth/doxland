@extends('layouts.site')

@section('title', __('admin.audit.pay').' - '.__('admin.title'))
@section('robots', 'noindex, nofollow')

@push('scripts')
@vite('resources/ts/entries/admin.ts')
@endpush

@section('content')
<div class="panel">
@include('admin.partials.head', ['section' => 'audit'])
<h3>{{ __('admin.audit.title') }} / {{ __('admin.audit.pay') }}</h3>
@include('admin.audit.partials.tabs', ['current' => 'pay'])
<p>{{ __('admin.audit.pay_text') }}</p>
@include('admin.partials.chain', ['entries' => $entries, 'oldest' => $next === null, 'result' => $result ?? null])
<form method="post" action="{{ route('admin.audit.verify') }}" class="pform">
@csrf
<div class="acts"><x-button>{{ __('admin.audit.verify') }}</x-button><span class="hint">{{ __('admin.audit.verify_hint') }}</span></div>
</form>
@include('admin.payments.partials.audit-rows', ['entries' => $entries])
@if ($next !== null || request()->routeIs('admin.audit.pay.before'))
<nav class="pager" aria-label="{{ __('common.pager.label') }}">@if (request()->routeIs('admin.audit.pay.before'))<a href="{{ url('/admin/audit/pay') }}">[&nbsp;{{ __('admin.audit.newest') }}&nbsp;]</a> @endif @if ($next !== null)<a href="{{ $next }}" rel="next">[&nbsp;{{ __('admin.audit.older') }}&nbsp;]</a>@endif</nav>
@endif
</div>
@endsection
