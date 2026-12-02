# 样本归属库（自测用）

真实归属库有获取门槛（ip2region xdb 需下载其数据文件、GeoLite2-ASN
需 MaxMind 免费账号），所以这里放两个脚本，用少量样本段生成
**格式正确**的最小库文件，供没有真实库时自测中心的解析路径：

```bash
python3 make_samples.py /tmp/geo-samples     # 生成 ip2region.xdb + geo_asn.mmdb
python3 verify_samples.py /tmp/geo-samples   # 用独立转写的读取逻辑校验
```

把生成的文件放进中心数据目录的 `geo/` 子目录，中心会在下一次入账前
自动加载（页脚会显示库版本）。样本段内容见 `make_samples.py` 头部注释
（北京/电信、上海/联通、Google、Acme 各一段，含运营商归属与组织归属
两种可信度样本）。

注意：`verify_samples.py` 是与 `src/geo.rs` 同逻辑的独立转写，只证明
样本文件与解析算法彼此自洽；与真实库文件的最终核对在首次放入真实
库时进行。
