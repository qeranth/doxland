# 停车场接口说明

这个服务记录市区各个停车场的空余车位，并以 JSON 格式对外提供。数据保存在 **PostgreSQL** 中。

## 本地运行

```bash
cp .env.example .env
make db
make run
```

## 接口列表

- `GET /levels` 查询各层空余车位
- `POST /stays` 记录车辆进入
- `DELETE /stays/{plate}` 记录车辆离开
