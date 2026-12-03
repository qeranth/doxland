@include('admin.partials.status-filter', [
    'current' => $current,
    'statuses' => ['web' => route('admin.audit'), 'core' => route('admin.audit.core'), 'pay' => url('/admin/audit/pay'), 'tg' => url('/admin/audit/tg')],
    'labels' => ['web' => __('admin.audit.web'), 'core' => __('admin.audit.core'), 'pay' => __('admin.audit.pay'), 'tg' => __('admin.audit.tg')],
])
