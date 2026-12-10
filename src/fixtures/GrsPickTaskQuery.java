package com.wumart.scm.wms.is.api.query.grs;

import java.util.Date;
import java.util.List;
import com.wumart.scm.framework.core.arch.service.contract.BaseQuery;

public class GrsPickTaskQuery extends BaseQuery {
    private Long whId;
    private Long epId;
    private String pickTaskNo;
    private List<String> pickTaskNoList;
    private Long vendorId;
    private String vendorCode;
    private List<String> vendorCodeList;
    private String productCode;
    private List<String> productCodeList;
    private String mrt;
    private List<String> mrtList;
    private String returnReason;
    private List<String> returnReasonList;
    private Integer palletQty;
    private Integer cartonQty;
    private Integer status;
    private Date creditNoteTriggerTime;
    private Date creditNoteTriggerTimeFrom;
    private Date creditNoteTriggerTimeTo;
    private Date createdTimeFrom;
    private Date createdTimeTo;
    private List<Integer> statusList;
}
