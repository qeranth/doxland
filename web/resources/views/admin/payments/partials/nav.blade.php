@php
    $paymentPages = [
        'overview' => url('/admin/payments'),
        'health' => url('/admin/payments/health'),
        'review' => url('/admin/payments/review'),
        'orders' => url('/admin/payments/orders'),
        'transfers' => url('/admin/payments/transfers'),
        'stars' => url('/admin/payments/stars'),
        'ledger' => url('/admin/payments/ledger'),
        'prices' => url('/admin/payments/prices'),
        'networks' => url('/admin/payments/networks'),
        'audit' => url('/admin/audit/pay'),
    ];
@endphp
<nav class="panel-filter" aria-label="{{ __('admin.payments.nav_label') }}">
<ul>
@foreach ($paymentPages as $page => $target)
<li><a href="{{ $target }}" @if (($paymentSection ?? null) === $page) aria-current="page" @endif>[&nbsp;{{ __('admin.payments.nav.'.$page) }}&nbsp;]</a></li>
@endforeach
</ul>
</nav>
